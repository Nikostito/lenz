//! A tab's Ruby tests, for run controls: the items one parse found (shared, names included) and the lines each spans
//! in the tab's current text. Edits move the lines without a parse, and a draft that does not parse keeps the last
//! list, so controls neither vanish nor drift while typing.

use lenz_content::highlight::{TestItem, TestItems, TestKind, TestStyle};
use std::sync::Arc;

/// Which runner a test belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Framework {
    RSpec,
    Minitest,
}

impl Framework {
    pub fn label(self) -> &'static str {
        match self {
            Framework::RSpec => "RSpec",
            Framework::Minitest => "Minitest",
        }
    }

    /// The runner of a test written in `style` in project-relative file `rel`: test-case classes are Minitest;
    /// `describe` / `it` blocks are RSpec unless the file sits in a `test` folder or is named `_test.rb` (Minitest's
    /// spec syntax).
    pub fn of(style: TestStyle, rel: &str) -> Framework {
        let (dirs, file) = rel.rsplit_once('/').unwrap_or(("", rel));
        let minitest_place = file.ends_with("_test.rb") || file.starts_with("test_") || dirs.split('/').any(|d| d == "test");
        match style {
            TestStyle::Unit => Framework::Minitest,
            TestStyle::Spec if minitest_place && !dirs.split('/').any(|d| d == "spec") => Framework::Minitest,
            TestStyle::Spec => Framework::RSpec,
        }
    }

    /// The runner of project-relative `rel` by its name and place alone, when that names a test file: `_spec.rb`
    /// as [`Framework::of`] places spec syntax, `_test.rb` and `test_*.rb` Minitest. Helpers (`spec_helper.rb`,
    /// `test_helper.rb`) and other files are not tests: `None`.
    pub fn of_file(rel: &str) -> Option<Framework> {
        let name = rel.rsplit_once('/').map_or(rel, |(_, n)| n);
        let stem = name.strip_suffix(".rb")?;
        if stem.ends_with("_spec") { return Some(Framework::of(TestStyle::Spec, rel)); }
        (stem.ends_with("_test") || (stem.starts_with("test_") && stem != "test_helper")).then_some(Framework::Minitest)
    }
}

/// The tests of one tab's text.
#[derive(Debug, Clone)]
pub struct TabTests {
    items: Arc<TestItems>,
    /// Each item's first and last line in the text of `version`, in item order (never decreasing by first line).
    lines: Arc<[(u32, u32)]>,
    /// The document version the lines are for.
    version: u64,
}

/// One test as the tab shows it now.
#[derive(Debug, Clone, Copy)]
pub struct Test<'a> {
    pub item: &'a TestItem,
    /// Its position in [`TabTests`], stable until the next parse replaces the list.
    pub index: usize,
    pub first_line: usize,
    pub last_line: usize,
}

impl Test<'_> {
    pub fn is_group(&self) -> bool {
        self.item.kind == TestKind::Group
    }
}

impl TabTests {
    pub(crate) fn new(items: Arc<TestItems>, version: u64) -> Self {
        let lines = items.items.iter().map(|t| (t.first_line, t.last_line)).collect();
        TabTests { items, lines, version }
    }

    /// The list for a new parse of `version`: the parse's own, unless the text does not parse and an earlier list
    /// (already moved to this version by edits) exists.
    pub(crate) fn parsed(previous: Option<&TabTests>, items: Arc<TestItems>, version: u64) -> TabTests {
        match previous {
            Some(kept) if items.syntax_errors && kept.version == version && !kept.items.items.is_empty() => kept.clone(),
            _ => TabTests::new(items, version),
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Not every test is listed (too many, or the parse hit its time limit).
    pub fn limited(&self) -> bool {
        self.items.limited
    }

    pub fn get(&self, index: usize) -> Option<Test<'_>> {
        let item = self.items.items.get(index)?;
        let &(first, last) = self.lines.get(index)?;
        Some(Test { item, index, first_line: first as usize, last_line: last as usize })
    }

    pub fn iter(&self) -> impl Iterator<Item = Test<'_>> {
        (0..self.len()).filter_map(|i| self.get(i))
    }

    /// The tests whose run control sits on lines `rows` (a viewport), outermost first on each line.
    pub fn starting_in(&self, rows: std::ops::Range<usize>) -> impl Iterator<Item = Test<'_>> {
        let from = self.lines.partition_point(|&(first, _)| (first as usize) < rows.start);
        (from..self.len()).map_while(move |i| self.get(i).filter(|t| t.first_line < rows.end))
    }

    /// Whether `test` is inside the group at `group` (at any depth).
    pub fn holds(&self, group: usize, test: &Test<'_>) -> bool {
        let mut parent = test.item.parent;
        // Parents come before their children, so the walk ends; the bound guards a malformed list.
        for _ in 0..self.len() {
            match parent {
                Some(p) if p as usize == group => return true,
                Some(p) => parent = self.items.items.get(p as usize).and_then(|t| t.parent),
                None => return false,
            }
        }
        false
    }

    /// The outermost test whose run control is on `line`.
    pub fn starting(&self, line: usize) -> Option<Test<'_>> {
        self.starting_in(line..line + 1).next()
    }

    /// The innermost test spanning `line`: what Run Test at Caret runs.
    pub fn at(&self, line: usize) -> Option<Test<'_>> {
        let end = self.lines.partition_point(|&(first, _)| first as usize <= line);
        (0..end).rev().find(|&i| self.lines.get(i).is_some_and(|&(_, last)| last as usize >= line)).and_then(|i| self.get(i))
    }

    /// The same tests after an edit from `previous` to `next`: each line moves with its text (`moved` maps a byte of
    /// `previous` to `next`); a test whose lines were deleted collapses onto the edit's line.
    pub(crate) fn edited(&self, previous: &crate::text::TextSnapshot, next: &crate::text::TextSnapshot, moved: impl Fn(usize) -> usize) -> TabTests {
        let line = |old: u32, end: bool| {
            let range = previous.reader_line_range(old as usize);
            let byte = if end { range.end } else { range.start };
            next.line_of(moved(byte)) as u32
        };
        let lines: Arc<[(u32, u32)]> = self.lines.iter().map(|&(first, last)| {
            let first = line(first, false);
            (first, line(last, true).max(first))
        }).collect();
        TabTests { items: self.items.clone(), lines, version: next.key().version }
    }
}

/// A test's name for status text and terminal titles: its own description, or the file for a whole-file run.
pub fn short_name(test: &Test<'_>) -> String {
    let name = &test.item.name;
    match (test.item.style, &test.item.method) {
        (TestStyle::Unit, Some(method)) => method.clone(),
        _ => name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lenz_content::highlight::{Language, Want, parse_with};

    fn parsed(src: &str, version: u64) -> TabTests {
        let items = parse_with(Language::Ruby, src.into(), Want { tests: true, ..Want::default() }, || true).and_then(|s| s.tests).unwrap();
        TabTests::new(Arc::new(items), version)
    }

    #[test]
    fn frameworks_follow_style_and_place() {
        assert_eq!(Framework::of(TestStyle::Unit, "test/models/post_test.rb"), Framework::Minitest);
        assert_eq!(Framework::of(TestStyle::Spec, "spec/models/post_spec.rb"), Framework::RSpec);
        assert_eq!(Framework::of(TestStyle::Spec, "test/models/post_test.rb"), Framework::Minitest, "Minitest's spec syntax");
        assert_eq!(Framework::of(TestStyle::Spec, "gems/a/test/calc_test.rb"), Framework::Minitest);
        assert_eq!(Framework::of(TestStyle::Spec, "lib/thing.rb"), Framework::RSpec);
    }

    #[test]
    fn test_files_are_known_by_name_and_helpers_are_not_tests() {
        assert_eq!(Framework::of_file("spec/models/post_spec.rb"), Some(Framework::RSpec));
        assert_eq!(Framework::of_file("test/models/post_spec.rb"), Some(Framework::Minitest), "spec syntax in a test folder");
        assert_eq!(Framework::of_file("test/models/post_test.rb"), Some(Framework::Minitest));
        assert_eq!(Framework::of_file("test/test_post.rb"), Some(Framework::Minitest));
        for not_a_test in ["test/test_helper.rb", "spec/spec_helper.rb", "spec/rails_helper.rb", "app/models/post.rb", "spec/post_spec.txt"] {
            assert_eq!(Framework::of_file(not_a_test), None, "{not_a_test}");
        }
    }

    #[test]
    fn lookups_use_the_current_lines() {
        let t = parsed("describe 'a' do\n  it 'b' do\n    x\n  end\n\n  it 'c' do; end\nend\n", 1);
        assert_eq!(t.starting(0).map(|t| t.item.name.as_str()), Some("a"));
        assert_eq!(t.at(2).map(|t| t.item.name.as_str()), Some("a b"));
        assert_eq!(t.starting(1).map(|t| t.item.name.as_str()), Some("a b"));
        assert!(t.starting(2).is_none());
        assert_eq!(t.at(4).map(|t| t.item.name.as_str()), Some("a"));
        assert_eq!(t.at(5).map(|t| t.item.name.as_str()), Some("a c"));
        assert_eq!(t.starting_in(1..6).map(|t| t.first_line).collect::<Vec<_>>(), [1, 5]);
        assert!(t.at(9).is_none());
    }

    #[test]
    fn a_draft_that_does_not_parse_keeps_the_previous_list() {
        let good = parsed("describe 'a' do\n  it 'b' do; end\n  it 'c' do; end\nend\n", 2);
        let broken = parse_with(Language::Ruby, "describe 'a' do\n  it 'b' do\n  it 'c' do; end\nend\n".into(), Want { tests: true, ..Want::default() }, || true).and_then(|s| s.tests).unwrap();
        assert!(broken.syntax_errors);
        let kept = TabTests::parsed(Some(&good), Arc::new(broken.clone()), 2);
        assert_eq!(kept.len(), 3);
        let fresh = TabTests::parsed(Some(&good), Arc::new(broken), 3);
        assert_ne!(fresh.len(), 3, "an earlier list for another version is not kept");
    }
}
