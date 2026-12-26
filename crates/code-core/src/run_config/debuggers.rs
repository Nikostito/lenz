//! The debuggers Lenz knows, by language: what each stops in, how it is started and what it is told.

use std::path::Path;

use lenz_content::highlight::{self, Language};

use super::{COMPOUND, Configuration, Contents, Found, GROUPS, Kind, Origin, frameworks::group_of};
use crate::test_run::Plan;

/// One debugger, a Debug Adapter Protocol server Lenz starts with the program.
pub struct Debugger {
    pub adapter: debug_core::Adapter,
    /// The languages whose files take breakpoints; a click on a line number there sets one.
    pub languages: &'static [Language],
    /// Extensions of templates that hold code: they take breakpoints with Toggle Breakpoint.
    pub templates: &'static [&'static str],
    /// The exception filters Stop on Exceptions turns on.
    pub exceptions: &'static [&'static str],
    /// What Evaluate says after its own hint.
    pub hint: &'static str,
    /// A plan under it, waiting for Lenz on the socket (last), in the opened folder.
    pub start: fn(Plan, &Path, &Path) -> Result<Plan, String>,
}

impl Debugger {
    /// Whether it reads files of `language`.
    fn speaks(&self, language: Option<Language>) -> bool {
        language.is_some_and(|l| self.languages.contains(&l))
    }

    fn template(&self, path: &Path) -> bool {
        path.extension().is_some_and(|e| self.templates.iter().any(|t| e == *t))
    }

    /// Whether it is sent the breakpoints of `path`: by its name, unless that says no language (`bin/worker`).
    pub fn takes(&self, path: &Path) -> bool {
        let language = highlight::detect(path, "");
        language.is_none() || self.speaks(language) || self.template(path)
    }
}

fn all() -> impl Iterator<Item = &'static Debugger> {
    GROUPS.iter().filter_map(|g| g.debugger)
}

/// Whether a debugger reads `language`, so that its files show the breakpoints' column.
pub fn debugged(language: Option<Language>) -> bool {
    all().any(|d| d.speaks(language))
}

/// The debugger that stops in `path`, a file of `language` (its name's when `None`), or why none does.
pub fn for_file(path: &Path, language: Option<Language>) -> Result<&'static Debugger, &'static str> {
    let language = language.or_else(|| highlight::detect(path, ""));
    all().find(|d| d.speaks(language) || d.template(path)).ok_or(match language {
        Some(Language::Go) => "Lenz has no debugger for Go yet",
        Some(Language::Python) => "Lenz has no debugger for Python yet",
        Some(Language::Java) => "Lenz has no debugger for Java yet",
        Some(Language::Rust) => "Lenz has no debugger for Rust yet",
        Some(Language::JavaScript) => "Lenz has no debugger for JavaScript yet",
        Some(Language::TypeScript | Language::Tsx) => "Lenz has no debugger for TypeScript yet",
        _ => "Lenz has no debugger for this kind of file",
    })
}

/// Why no debugger is sent the breakpoints of `path`, if none is.
pub fn unused(path: &Path) -> Option<&'static str> {
    if all().any(|d| d.takes(path)) { None } else { for_file(path, None).err() }
}

/// The debugger of configurations of `kind`, or why there is none: a command is debugged as the project's language.
pub fn for_kind(kind: Kind, found: &Found) -> Result<&'static Debugger, &'static str> {
    match group_of(kind).filter(|g| !g.manifests.is_empty()) {
        Some(g) => g.debugger.ok_or("Lenz has no debugger for this yet"),
        None => GROUPS.iter().filter(|g| found.has(g)).find_map(|g| g.debugger).ok_or("Lenz cannot tell what language a command runs, so it cannot debug it here"),
    }
}

/// Why `c` cannot be debugged; `all` holds the configurations a compound lists.
pub fn undebuggable(c: &Configuration, all: &Contents, found: &Found) -> Option<&'static str> {
    if c.kind != &COMPOUND { return for_kind(c.kind, found).err() }
    let one = |m: &Configuration| m.origin == Origin::File && m.starts_alone() && for_kind(m.kind, found).is_ok() && c.members().contains(&m.name);
    if all.configurations.iter().any(one) { None } else { Some("None of its configurations has a debugger") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Found, ruby, COMMAND, find};

    #[test]
    fn a_file_belongs_to_the_debugger_of_its_language_or_says_why_to_none() {
        let named = |p: &str| for_file(Path::new(p), None).map(|d| d.adapter.id);
        for p in ["a.rb", "Rakefile", "Gemfile", "config.ru", "lib/tasks/x.rake", "app/views/show.html.erb", "app/views/show.html.haml", "show.json.jbuilder", "feed.xml.builder", "show.html.slim", "show.html.arb", "show.json.rabl"] { assert_eq!(named(p), Ok("rdbg"), "{p}") }
        assert_eq!(for_file(Path::new("bin/worker"), Some(Language::Ruby)).map(|d| d.adapter.id), Ok("rdbg"), "read as Ruby by its first line");
        for (p, language) in [("main.go", "Go"), ("a.py", "Python"), ("A.java", "Java"), ("a.rs", "Rust"), ("a.js", "JavaScript"), ("a.ts", "TypeScript"), ("a.tsx", "TypeScript")] {
            assert_eq!(named(p), Err(&*format!("Lenz has no debugger for {language} yet")), "{p}");
        }
        for p in ["README.md", "notes.txt", "bin/worker"] { assert_eq!(named(p), Err("Lenz has no debugger for this kind of file"), "{p}") }
    }

    #[test]
    fn a_debugger_takes_the_breakpoints_of_its_files_and_of_those_whose_name_says_nothing() {
        for p in ["app/x.rb", "bin/worker", "show.html.erb"] { assert!(ruby::RDBG.takes(Path::new(p)), "{p}"); assert_eq!(unused(Path::new(p)), None) }
        for p in ["main.go", "README.md"] { assert!(!ruby::RDBG.takes(Path::new(p)), "{p}") }
        assert_eq!(unused(Path::new("main.go")), Some("Lenz has no debugger for Go yet"));
    }

    #[test]
    fn a_command_is_debugged_as_the_projects_language() {
        let d = tempfile::tempdir().unwrap();
        let why = "Lenz cannot tell what language a command runs, so it cannot debug it here";
        assert_eq!(for_kind(&COMMAND, &Found::default()).map(|d| d.adapter.id), Err(why));
        assert_eq!(for_kind(&COMMAND, &find(d.path(), ["lib/a.rb"])).map(|d| d.adapter.id), Ok("rdbg"));
        assert_eq!(for_kind(&ruby::RSPEC, &Found::default()).map(|d| d.adapter.id), Ok("rdbg"));
    }
}
