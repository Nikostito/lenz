//! What a Run Configuration runs with: the table of frameworks, by language. Each entry says how its form looks, what
//! it writes in the project's file and what command it becomes; the dialog, the choosers and both editors read it
//! here. A new framework is a new entry with its own code.

use std::path::{Path, PathBuf};

use super::{Configuration, Debugger};
use crate::{semantics::provider::Settings, test_run::{Plan, Report, Target}};

/// A configuration's framework: its entry in the table.
pub type Kind = &'static Framework;

/// One entry of the table; entries are the same when their ids are.
pub struct Framework {
    /// Its name in the project's file (`kind = "rails-server"`).
    pub id: &'static str,
    /// Its name in menus and messages.
    pub label: &'static str,
    /// The heading of its configurations in the dialog's tree.
    pub heading: &'static str,
    pub icon: Icon,
    /// Its whole form, in order; [`NAME`], arguments, [`ENV`] and [`CWD`] are in every one but [`COMPOUND`]'s.
    pub fields: &'static [Field],
    /// The command `c` starts as a row shows it, without `c`'s arguments.
    pub line: fn(c: &Configuration) -> String,
    /// The command `c` starts at `place`, without `c`'s arguments and variables, which every kind takes alike.
    pub plan: fn(c: &Configuration, place: &Place) -> Result<Plan, String>,
    /// How its tests are found, run from the editor and read, for a test framework.
    pub tests: Option<&'static Tests>,
}

/// The variables a language's settings give its programs.
type Env = [(String, String)];

/// A test framework's side of running tests from the editor.
pub struct Tests {
    /// Whether a file, by its path in the project, holds this framework's tests.
    pub file: fn(&str) -> bool,
    /// The folder of the project a test file belongs to, not above the opened folder.
    pub home: fn(&Path, Option<&Path>) -> PathBuf,
    /// The command that runs these tests from their project's folder, in its language's environment.
    pub plan: fn(&[Target], &Path, &Env) -> Result<Plan, String>,
    /// Has a command write each test's result to the report's file.
    pub report: fn(&mut Plan, &Report),
}

impl PartialEq for Framework {
    fn eq(&self, other: &Self) -> bool { self.id == other.id }
}

impl Eq for Framework {}

impl std::fmt::Debug for Framework {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.id) }
}

/// What a framework's icon stands for; each editor draws its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Server,
    Terminal,
    Task,
    File,
    Tests,
    Several,
}

/// A field of a framework's form.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// Its key in the project's file.
    pub key: &'static str,
    pub label: &'static str,
    /// Shown greyed in an empty field.
    pub placeholder: &'static str,
    pub input: Input,
    /// What is said when it is empty, for a field that must be filled.
    pub missing: Option<&'static str>,
    pub part: Part,
}

impl Field {
    pub(super) const fn new(key: &'static str, label: &'static str, placeholder: &'static str, input: Input, part: Part) -> Self {
        Self { key, label, placeholder, input, missing: None, part }
    }

    /// The field, which must be filled: `missing` says so.
    pub(super) const fn needed(self, missing: &'static str) -> Self {
        Self { missing: Some(missing), ..self }
    }

    /// What is wrong with `text` as this field's path, read from the configuration's folder `cwd`. A program may also
    /// be a name looked up on `PATH`, or an absolute path.
    pub(crate) fn path_error(&self, cwd: Option<&str>, text: &str) -> Option<&'static str> {
        let checked = match self.input {
            Input::Path => true,
            Input::Program => text.contains('/') && !Path::new(text).has_root(),
            _ => false,
        };
        (checked && !super::inside(cwd, text)).then_some("The path must stay inside the project")
    }
}

/// What a field holds, and how it is typed.
#[derive(Clone, Copy, Debug)]
pub enum Input {
    Text,
    /// A number up to 65535.
    Port,
    /// Arguments, typed as in a shell.
    Args,
    /// Variables, typed as `NAME=value` pairs.
    Env,
    /// A file or folder of the project.
    Path,
    /// A program: a name looked up on `PATH`, or a path.
    Program,
    /// A folder of the project, chosen from its folders.
    Folder,
    /// Text, with the usual values to choose from and more that the project has.
    Choice { usual: &'static [&'static str], more: fn(&Place) -> Vec<String> },
    /// Other configurations of the file, by name.
    Members,
}

/// The parts of a form, drawn a little apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    /// What runs.
    What,
    /// How it runs.
    How,
}

pub const NAME: Field = Field::new("name", "Name", "", Input::Text, Part::Name).needed("It needs a name");
pub const ENV: Field = Field::new("env", "Environment variables", "NAME=value OTHER='with spaces'", Input::Env, Part::How);
pub const CWD: Field = Field::new("cwd", "Working directory", "the project folder", Input::Folder, Part::How);

/// The arguments field, under the name its framework gives it.
pub(super) const fn args(label: &'static str) -> Field {
    Field::new("args", label, "as in a shell: -p 4000 --name 'my app'", Input::Args, Part::What)
}

/// Where a configuration runs: the opened folder, the configuration's own, and the environment its language's
/// provider settings give.
pub struct Place {
    pub root: PathBuf,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

/// The frameworks of one language, under its name in the list of them, and how its projects are found.
pub struct Group {
    pub name: &'static str,
    pub frameworks: &'static [Kind],
    /// The files that make their folder a project of its own (`bin/rails`: the folder of its `bin`).
    pub manifests: &'static [&'static str],
    /// Whether a file, by its name, means that the project has this language.
    pub file: fn(&str) -> bool,
    /// What the project in a folder offers without a file of configurations.
    pub offers: fn(&Path) -> Vec<Configuration>,
    /// The configuration that runs a file (Run Current File), named by its path from its project's folder; `None` for one
    /// it cannot run.
    pub open_file: fn(&str) -> Option<Configuration>,
    /// The environment its language server's settings give, which its programs run in too.
    pub env: fn(&Settings) -> Vec<(String, String)>,
    /// The debugger its programs run under, once Lenz knows one.
    pub debugger: Option<&'static Debugger>,
}

pub static GROUPS: &[&Group] = &[&super::ruby::GROUP, &OTHER, #[cfg(test)] &UNDEBUGGED_GROUP];

/// Every framework, in the order they are listed.
pub fn frameworks() -> impl Iterator<Item = Kind> {
    GROUPS.iter().flat_map(|g| g.frameworks.iter().copied())
}

/// The framework named `id` in a project's file.
pub fn framework(id: &str) -> Option<Kind> {
    frameworks().find(|k| k.id == id)
}

/// The framework whose tests the file at project-relative `rel` holds, by its name and place.
pub fn test_framework(rel: &str) -> Option<Kind> {
    frameworks().find(|k| k.tests.is_some_and(|t| (t.file)(rel)))
}

/// Whether Lenz runs tests of `path`'s language.
pub fn runs_tests(path: &Path) -> bool {
    let path = path.to_string_lossy();
    GROUPS.iter().any(|g| (g.file)(&path) && g.frameworks.iter().any(|k| k.tests.is_some()))
}

/// The group `kind` is in.
pub(super) fn group_of(kind: Kind) -> Option<&'static Group> {
    GROUPS.iter().copied().find(|g| g.frameworks.contains(&kind))
}

/// What belongs to no language.
static OTHER: Group = Group {
    name: "Other",
    frameworks: &[&COMMAND, &COMPOUND],
    manifests: &[],
    file: |_| false,
    offers: |_| Vec::new(),
    open_file: |_| None,
    env: |_| Vec::new(),
    debugger: None,
};

/// Any program.
pub static COMMAND: Framework = Framework {
    id: "command",
    label: "Command",
    heading: "Command",
    icon: Icon::Terminal,
    fields: &[NAME, Field::new("program", "Program", "bin/dev, or a command on PATH", Input::Program, Part::What).needed("A command needs its program"), args("Arguments"), ENV, CWD],
    line: |c| c.text("program").unwrap_or_default().to_owned(),
    plan: |c, place| {
        let program = c.text("program").unwrap_or_default();
        // A path (`bin/dev`) is the folder's; a bare name is looked up on the run's PATH.
        Ok(place.starts(c, if program.contains('/') { place.file(program).into() } else { program.into() }, Vec::new()))
    },
    tests: None,
};

/// Several configurations started together: it runs nothing itself.
pub static COMPOUND: Framework = Framework {
    id: "compound",
    label: "Compound",
    heading: "Compound",
    icon: Icon::Several,
    fields: &[NAME, Field::new("configurations", "Configurations", "", Input::Members, Part::What).needed("Choose the configurations it starts")],
    line: |c| c.members().join(", "),
    plan: |_, _| Err("A compound starts other configurations".into()),
    tests: None,
};

/// A language Lenz does not debug, as each new one starts.
#[cfg(test)]
static UNDEBUGGED_GROUP: Group = Group { name: "Undebugged", frameworks: &[&UNDEBUGGED], manifests: &["undebugged.toml"], ..OTHER };

#[cfg(test)]
pub(super) static UNDEBUGGED: Framework = Framework { id: "undebugged", label: "Undebugged", heading: "Undebugged", ..COMMAND };
