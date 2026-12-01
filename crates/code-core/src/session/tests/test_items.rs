use super::*;

fn names_and_lines(s: &Session) -> Vec<(usize, String)> {
    s.state().tests().map(|t| t.iter().map(|t| (t.first_line, t.item.name.clone())).collect()).unwrap_or_default()
}

/// Apply one edit to the active tab, as typing or pasting would.
fn edit(s: &mut Session, range: std::ops::Range<usize>, text: &str) {
    let tab = s.state().active().unwrap().id();
    let expected = s.state().current_source().unwrap().key();
    s.dispatch(Command::Edit { tab, expected, edits: vec![crate::text::TextEdit { range, text: text.into() }], kind: crate::text::EditKind::Paste });
}

#[test]
fn a_ruby_tab_lists_its_tests_and_they_follow_edits_until_the_next_parse() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("proj");
    let spec = "RSpec.describe Post do\n  it 'saves' do\n    expect(1).to eq 1\n  end\n\n  it 'loads' do\n  end\nend\n";
    let mut s = project_with(&root, &[("Gemfile", "\n"), ("spec/post_spec.rb", spec), ("lib/post.rb", "class Post; end\n")], "spec/post_spec.rb");
    assert_eq!(names_and_lines(&s), [(0, "Post".to_string()), (1, "Post saves".into()), (5, "Post loads".into())]);

    // Two lines typed above: every control moves down at once, before any parse answers.
    edit(&mut s, 0..0, "# frozen_string_literal: true\n\n");
    assert_eq!(names_and_lines(&s).iter().map(|(l, _)| *l).collect::<Vec<_>>(), [2, 3, 7], "moved with the text");
    settle(&mut s, |s| s.state().highlights().is_some());
    assert_eq!(names_and_lines(&s).iter().map(|(l, _)| *l).collect::<Vec<_>>(), [2, 3, 7], "and the parse agrees");

    // Half-typed block: the draft does not parse, and the controls stay.
    let at = s.state().current_source().unwrap().line_range(6).unwrap().start;
    edit(&mut s, at..at, "  it 'new' do\n");
    settle(&mut s, |s| s.state().highlights().is_some());
    assert_eq!(names_and_lines(&s).len(), 3, "kept while the draft does not parse: {:?}", names_and_lines(&s));
    let at = s.state().current_source().unwrap().line_range(7).unwrap().start;
    edit(&mut s, at..at, "  end\n");
    settle(&mut s, |s| s.state().highlights().is_some());
    assert_eq!(names_and_lines(&s).iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), ["Post", "Post saves", "Post new", "Post loads"]);
    let caret_test = s.state().tests().unwrap().at(4).map(|t| t.item.name.clone());
    assert_eq!(caret_test.as_deref(), Some("Post saves"));

    // Ruby sources that are not tests are not searched for any.
    open_and_settle(&mut s, &root.join("lib/post.rb"));
    assert!(s.state().tests().is_none());
}
