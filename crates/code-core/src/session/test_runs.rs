//! Running tests: the run commands, the run in its own terminal tab, the results its reporter writes, Show
//! Difference and failure navigation. The command line comes from [`crate::test_run`]; results live in
//! [`crate::test_results`] on the state the adapters draw.

use super::*;
use crate::run_config::{self, Configuration, Kind, ruby::MINITEST, runs_tests, test_framework};
use crate::test_items::{TabTests, Test, ruby_framework};
use crate::test_report::{self as report, Event};
use crate::test_results::{Difference, Entry, Frame, Outcome};
use crate::test_run::{Selector, Target};

/// The terminal tab test runs reuse.
const REUSE: &str = "lenz-tests";

/// The most bytes of file arguments a folder's run passes: one command line holds them on every system (macOS allows
/// 1 MiB with the environment). About 5,000 test files; a larger folder is run a subfolder at a time.
const DIRECTORY_ARGS: usize = 256 << 10;

/// Why a file of a language without a test framework in the table runs no tests.
const NO_RUNNER: &str = "Lenz has no test runner for this kind of file yet";

#[derive(Default)]
pub(super) struct TestRuns {
    next: u64,
    run: Option<Run>,
    last: Option<Last>,
    dir: Option<PrivateDir>,
    reporter: Option<PathBuf>,
    /// Lenz Diff opens for this failure (file, name) when the adapter next asks.
    difference: Option<(PathBuf, String)>,
    /// The failure Next / Previous Failure last showed (an index into the last run's failures).
    failure: Option<usize>,
    /// The Run Tests for Changes request whose files are awaited.
    changed_request: Option<u64>,
    /// The next run starts under the debugger (Debug Test at Caret).
    pub(super) debug_next: bool,
}

/// The last run, for Rerun.
#[derive(Clone)]
enum Last {
    /// Tests run from the editor, and what a folder's run was called (`spec/models (12 files)`).
    Targets(Vec<Target>, Option<String>),
    /// A Run Configuration of a test framework.
    Configuration(Box<Configuration>),
}

struct Run {
    id: u64,
    terminal: crate::terminal::Id,
    generation: u64,
    cwd: PathBuf,
    reader: Option<report::Reader>,
    label: String,
    counted: crate::test_results::Summary,
    finished: bool,
    auto_opened: bool,
}

impl TestRuns {
    /// A new id: for a run, a Show Difference folder or a Run Tests for Changes request.
    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// Another folder opened: the last run's configuration is not of it (its tests, by their whole paths, still run).
    pub(super) fn forget_configuration(&mut self) {
        self.last.take_if(|l| matches!(l, Last::Configuration(_)));
    }

    /// The private folder, made when first needed.
    fn private_dir(&mut self) -> std::io::Result<PathBuf> {
        if let Some(dir) = &self.dir { return Ok(dir.0.clone()); }
        Ok(self.dir.insert(PrivateDir::new()?).0.clone())
    }
}

/// A folder only this user can read, removed when Lenz exits: report files and Show Difference's values.
pub(super) struct PrivateDir(pub(super) PathBuf);

impl PrivateDir {
    pub(super) fn new() -> std::io::Result<Self> {
        let base = std::env::temp_dir();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let mut last = None;
        for attempt in 0..8u32 {
            let dir = base.join(format!("lenz-tests-{}-{nanos:x}-{attempt}", std::process::id()));
            match lenz_content::write::private_dir_builder().create(&dir) {
                Ok(()) => return Ok(PrivateDir(dir)),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no private folder")))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the run controls of a test start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunScope {
    /// The innermost test around the caret.
    Caret,
    /// The test whose control is on this 0-based line.
    Line(usize),
    /// The whole active file (or, for a source file, its test).
    File,
    /// The explorer's highlighted file, as [`RunScope::File`] would run it; a highlighted folder, every test in
    /// it and in the folders inside it.
    Explorer,
    /// Every test in the active file's folder and in the folders inside it.
    Directory,
}

impl State {
    pub fn test_results(&self) -> &crate::test_results::TestResults {
        &self.test_results
    }

    /// The run controls a tab shows on lines `rows`: one per line with a test, with the test's last result.
    pub fn test_controls(&self, tab: TabId, rows: std::ops::Range<usize>) -> Vec<crate::test_results::Control> {
        if let Some(runs) = self.host_runs(tab) {
            return runs.iter().filter(|r| rows.contains(&r.line)).map(|r| crate::test_results::Control { line: r.line, group: false, mark: r.mark, stale: false }).collect();
        }
        let Some(tests) = self.language_tests(tab) else { return Vec::new() };
        let Some(t) = self.tabs.iter().find(|t| t.id == tab) else { return Vec::new() };
        self.test_results.controls(&t.source, tests, rows)
    }

    /// The run control on 0-based `line` of a tab, if a test starts there.
    pub fn test_control(&self, tab: TabId, line: usize) -> Option<crate::test_results::Control> {
        self.test_controls(tab, line..line + 1).into_iter().next()
    }

    /// What the run control on `line` of a tab says when pointed at (or the caret is on its line).
    pub fn test_control_tooltip(&self, tab: TabId, line: usize) -> Option<String> {
        if let Some(runs) = self.host_runs(tab) { return runs.iter().find(|r| r.line == line).map(|r| r.tip.clone()); }
        let tests = self.language_tests(tab)?;
        let t = self.tabs.iter().find(|t| t.id == tab)?;
        self.test_results.tooltip(&t.source, tests, line)
    }

    /// Tab `id`'s tests, unless the host app hides running them.
    fn language_tests(&self, tab: TabId) -> Option<&TabTests> {
        if self.hidden(CommandId::RunTestAtCaret) { return None; }
        self.tabs.iter().find(|t| t.id == tab).and_then(Tab::runnable_tests)
    }

    /// Whether a tab shows run controls on any line: a view reserves their gutter column only then, so other files'
    /// text never moves. Cheap enough to ask on every layout.
    pub fn has_test_controls(&self, tab: TabId) -> bool {
        self.host_runs(tab).is_some() || self.language_tests(tab).is_some()
    }

    /// Whether to open Lenz Diff by itself for a run's first value mismatch.
    pub fn open_diff_on_mismatch(&self) -> bool {
        self.settings.open_diff_on_mismatch
    }
}

impl Tab {
    /// The tab's tests, when it has any.
    pub(super) fn runnable_tests(&self) -> Option<&TabTests> {
        self.tests.as_ref().filter(|t| !t.is_empty())
    }
}

impl Session {

    /// What the run control on the active tab's caret line runs and its last result (`None`: no control there).
    pub fn caret_test_tooltip(&self) -> Option<String> {
        let tab = self.state.active()?;
        self.state.test_control_tooltip(tab.id, self.caret_line(tab)?)
    }

    /// The 0-based line of `tab`'s caret.
    pub(super) fn caret_line(&self, tab: &Tab) -> Option<usize> {
        let doc = self.state.source(tab.id)?;
        let at = tab.selection().map_or_else(|| doc.reader_line_range(tab.top_line.min(doc.line_count().saturating_sub(1))).start, |s| s.head);
        Some(doc.line_of(at))
    }

    /// Why no test run can start now, whatever it runs.
    fn run_blocked(&self) -> Option<&'static str> {
        self.terminal_disabled(CommandId::NewTerminal).or_else(|| self.state.test_results.running().then_some("A test run is in progress"))
    }

    /// Why a file's tests cannot run now; `dirty`: it has unsaved changes in an open tab.
    fn run_file_blocked(&self, dirty: bool) -> Option<&'static str> {
        self.terminal_disabled(CommandId::NewTerminal)
            .or_else(|| dirty.then_some("Save the file first"))
            .or_else(|| self.state.test_results.running().then_some("A test run is in progress"))
    }

    /// Why the active file's tests cannot run now.
    fn test_file_disabled(&self) -> Option<&'static str> {
        let Some(tab) = self.state.active() else { return self.terminal_disabled(CommandId::NewTerminal).or(Some("No file is open")) };
        self.run_file_blocked(tab.untitled() || self.state.view(tab.id).is_some_and(|v| v.dirty()))
    }

    /// Whether `path` is a file of the open project.
    fn project_file(&self, path: &Path) -> bool {
        self.state.project.as_ref().is_some_and(|p| p.relative(path).is_some_and(|rel| p.has_file(&rel)))
    }

    /// Run Tests' refusal, said as a notice.
    fn run_refused(&mut self, why: &str) -> Effect {
        self.command(Command::Notice(format!("Run Tests: {why}")))
    }

    /// `file`'s path in the open project, else the whole path: what decides its runner.
    fn project_relative(&self, file: &Path) -> String {
        self.state.project.as_ref().and_then(|p| p.relative(file)).map_or_else(|| file.to_string_lossy().into_owned(), |r| r.to_string())
    }

    /// Whether a tab's menus offer running tests: a file Lenz runs tests of, with some, or one in the open project (a source file
    /// runs its test). A scratch file outside the project gets none.
    pub(super) fn offers_test_runs(&self, tab: &Tab) -> bool {
        runs_tests(&tab.source)
            && (tab.runnable_tests().is_some() || self.project_file(&tab.source))
    }

    /// A tab's run entries in its menus: its file, then (for a file of the open project) its folder's tests.
    pub(super) fn run_file_entries(&self) -> Vec<MenuEntry> {
        let folder = self.state.active().is_some_and(|t| !t.untitled() && self.project_file(&t.source));
        let mut entries = vec![MenuEntry::Command(CommandId::RunTestsInFile)];
        if folder { entries.push(MenuEntry::Command(CommandId::RunTestsInDirectory)); }
        entries.push(MenuEntry::Separator);
        entries
    }

    pub(super) fn test_disabled(&self, id: CommandId) -> Option<&'static str> {
        let has_tests = || self.state.active().and_then(Tab::runnable_tests).is_some();
        match id {
            CommandId::RunTestAtCaret => self.test_file_disabled().or_else(|| {
                let tab = self.state.active()?;
                let Some(tests) = tab.runnable_tests() else { return Some(if runs_tests(&tab.source) { "No tests in this file" } else { NO_RUNNER }) };
                let line = self.caret_line(tab)?;
                tests.at(line).is_none().then_some("No test at the caret")
            }),
            CommandId::RunTestsInFile => self.test_file_disabled().or_else(|| {
                if has_tests() { return None; }
                let tab = self.state.active()?;
                if !runs_tests(&tab.source) { return Some(NO_RUNNER); }
                // A source file runs its test, found when the command runs.
                let Some(rel) = self.state.project.as_ref().and_then(|p| p.relative(&tab.source)) else { return Some("Open the file's project folder first") };
                crate::test_scaffold::is_test_path(&rel).then_some("No tests in this file")
            }),
            CommandId::RunTestsInDirectory => self.run_blocked().or_else(|| {
                let Some(tab) = self.state.active() else { return Some("No file is open") };
                (tab.untitled() || !self.project_file(&tab.source)).then_some("Open the file's project folder first")
            }),
            CommandId::RunExplorerTests => {
                // A folder runs every test in it; which those are is found when it runs.
                if self.explorer_folder().is_some() { return self.run_blocked(); }
                let Some(path) = self.explorer_path().filter(|p| self.project_file(p)) else { return Some("Highlight a file or a folder in the explorer") };
                if !runs_tests(&path) { return Some(NO_RUNNER); }
                self.run_file_blocked(self.state.tabs.iter().any(|t| t.source == path && self.state.view(t.id).is_some_and(|v| v.dirty())))
            }
            CommandId::RerunTests => self.test_runs.last.is_none().then_some("No test run yet").or_else(|| self.run_blocked()),
            CommandId::RerunFailedTests => self.run_blocked()
                .or_else(|| self.state.test_results.failures().next().is_none().then_some("No failed tests in the last run")),
            CommandId::StopTestRun => (!self.state.test_results.running()).then_some("No test run is in progress"),
            CommandId::ShowTestDifference => self.difference_target().is_none().then_some("No failed comparison to show"),
            CommandId::ShowTestResults => (self.test_runs.last.is_none() && self.state.test_results.files().next().is_none()).then_some("No test run yet"),
            CommandId::NextTestFailure | CommandId::PreviousTestFailure => self.state.test_results.failures().next().is_none().then_some("No test failures"),
            CommandId::RunLocalChangesTests | CommandId::RunBranchChangesTests => {
                self.run_blocked().or_else(|| self.state.project.is_none().then_some("No folder is open"))
            }
            _ => None,
        }
    }

    /// The folder the explorer highlights (the open folder itself when nothing is), when it is one of the project's.
    fn explorer_folder(&self) -> Option<PathBuf> {
        let project = self.state.project.as_ref()?;
        let path = self.explorer_path()?;
        let rel = project.relative(&path)?;
        (rel.is_empty() || project.has_dir(&rel)).then_some(path)
    }

    pub(super) fn run_tests(&mut self, scope: RunScope) -> Effect {
        // A click on a host's run control (both adapters send the line clicked) is the host's to act on.
        if let RunScope::Line(line) = scope
            && let Some(tab) = self.state.active().filter(|t| self.state.host_runs(t.id).is_some_and(|runs| runs.iter().any(|r| r.line == line)))
        {
            let n = self.state.host_run_click.as_ref().map_or(0, |c| c.0) + 1;
            self.state.host_run_click = Some((n, tab.source.clone(), line));
            return Effect { repaint: true, ..Effect::default() };
        }
        let id = match scope {
            RunScope::Caret | RunScope::Line(_) => CommandId::RunTestAtCaret,
            RunScope::File => CommandId::RunTestsInFile,
            RunScope::Explorer => CommandId::RunExplorerTests,
            RunScope::Directory => CommandId::RunTestsInDirectory,
        };
        let refusal = match scope {
            RunScope::Line(_) => self.state.hidden(id).then_some(HOST_HIDDEN).or_else(|| self.test_file_disabled()),
            _ => self.disabled(id),
        };
        if let Some(why) = refusal { return self.run_refused(why); }
        let folder = match scope {
            RunScope::Explorer => self.explorer_folder(),
            RunScope::Directory => self.state.active().and_then(|tab| tab.source.parent().map(Path::to_path_buf)),
            _ => None,
        };
        if let Some(folder) = folder { return self.run_directory(&folder); }
        let target = match scope {
            RunScope::Directory => return Effect::default(),
            RunScope::Explorer => match self.explorer_path() {
                Some(file) => self.file_target(file),
                None => return Effect::default(),
            },
            RunScope::File => match self.state.active() {
                Some(tab) => self.file_target(tab.source.clone()),
                None => return Effect::default(),
            },
            RunScope::Caret | RunScope::Line(_) => {
                let Some(tab) = self.state.active() else { return Effect::default() };
                let rel = self.project_relative(&tab.source);
                match (scope, tab.runnable_tests()) {
                    (RunScope::Line(line), Some(tests)) => tests.starting(line).map(|t| target_of(&tab.source, &rel, tests, &t)).ok_or_else(|| "No test on that line".to_owned()),
                    (_, Some(tests)) => self.caret_line(tab).and_then(|line| tests.at(line)).map(|t| target_of(&tab.source, &rel, tests, &t)).ok_or_else(|| "No test at the caret".to_owned()),
                    (_, None) => Err("No tests in this file".to_owned()),
                }
            }
        };
        match target {
            Ok(target) => self.start_tests(vec![target], None, None),
            Err(why) => self.run_refused(&why),
        }
    }

    /// Run every test in project folder `dir` and the folders inside it: the test files the project's inventory lists
    /// there (so nothing its ignore rules leave out), by their names. One run takes one runner in one project; when
    /// the folder holds more (RSpec and Minitest, or several projects), the most numerous runs and the rest is named.
    fn run_directory(&mut self, dir: &Path) -> Effect {
        let Some(project) = self.state.project.as_ref() else { return self.run_refused("Open the folder's project first") };
        let Some(rel) = project.relative(dir) else { return self.run_refused("Open the folder's project first") };
        let shown = if rel.is_empty() { ".".to_owned() } else { rel.to_string() };
        let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        let root = project.root().to_path_buf();
        let paths = project.paths();
        let tests: Vec<(String, Kind)> = paths.iter().filter(|p| p.starts_with(&prefix)).filter_map(|p| test_framework(p).map(|f| (p.to_string(), f))).collect();
        if tests.is_empty() { return self.run_refused(&format!("No tests in {shown}")); }
        // Tests run from the saved files: an unsaved one would run as it was.
        let dirty = self.state.tabs.iter().find(|t| self.state.view(t.id).is_some_and(|v| v.dirty())
            && project.relative(&t.source).is_some_and(|r| tests.iter().any(|(p, _)| **p == *r)));
        if let Some(tab) = dirty { return self.run_refused(&format!("Save {} first", tab.title())); }
        let mut groups = by_home(&root, tests).into_iter();
        let Some(((_, framework), files)) = groups.next() else { return Effect::default() };
        if files.iter().map(|f| f.len() + 1).sum::<usize>() > DIRECTORY_ARGS {
            return self.run_refused(&format!("{shown} holds {} test files, more than one command line takes; run a folder inside it", files.len()));
        }
        let left: usize = groups.map(|(_, files)| files.len()).sum();
        let what = format!("{shown} ({})", if files.len() == 1 { "1 file".to_owned() } else { format!("{} files", files.len()) });
        let targets = files.iter().map(|rel| Target::whole(root.join(rel), framework)).collect();
        let effect = self.start_tests(targets, None, Some(what));
        if left > 0 && self.state.test_results.running() {
            self.state.messages.push(format!("{left} test {} in {shown} not run with them (another runner or project); run {} separately", if left == 1 { "file" } else { "files" }, if left == 1 { "it" } else { "them" }));
        }
        effect
    }

    /// The whole of `file`: an open test file's parse names its runner, else its name and place do; a
    /// source file runs its test, as Go to Test finds it.
    fn file_target(&self, file: PathBuf) -> Result<Target, String> {
        let rel = self.project_relative(&file);
        let open = self.state.tabs.iter().find(|t| t.source == file).and_then(Tab::runnable_tests);
        if let Some(framework) = open.map(|tests| framework_of(tests, &rel)).or_else(|| test_framework(&rel)) {
            return Ok(Target::whole(file, framework));
        }
        if crate::test_scaffold::is_test_path(&rel) { return Err("No tests in this file".into()); }
        let project = self.state.project.as_ref().ok_or("Open the file's project folder first")?;
        let paths = project.paths();
        let found = crate::relevant::counterparts(&rel, paths.iter().map(|p| &**p))?;
        let test = found.candidates.first().ok_or("No test found")?;
        Ok(Target::whole(project.root().join(test), test_framework(test).unwrap_or(&MINITEST)))
    }

    /// Starts `targets` (one framework). `names` are the tests' names for their marks
    /// (`None`: from the targets' items); `what` names the run when its targets alone would not (a folder's).
    pub(super) fn start_tests(&mut self, targets: Vec<Target>, names: Option<Vec<Option<String>>>, what: Option<String>) -> Effect {
        if let Some(why) = self.run_blocked() { return self.run_refused(why); }
        let Some(first) = targets.first() else { return self.run_refused("No tests to run") };
        let stop = self.state.project.as_ref().map(|p| p.root().to_path_buf());
        let kind = first.framework;
        let Some(tests) = kind.tests else { return self.run_refused(NO_RUNNER) };
        let home = (tests.home)(&first.file, stop.as_deref());
        // What its language server runs in (Ruby's `providers.ruby-lsp`): a Dock launch has no other.
        let env = run_config::env(kind, &self.state.found, self.state.semantics.settings());
        let mut plan = match (tests.plan)(&targets, &home, &env) {
            Ok(plan) => plan,
            Err(why) => return self.run_refused(&why),
        };
        if let Some(what) = &what { plan.label = format!("{}: {what}", kind.label); }
        let names = names.unwrap_or_else(|| targets.iter().map(|t| self.target_name(t)).collect());
        let marks = targets.iter().zip(names).map(|(t, name)| (t.file.clone(), name)).collect();
        self.start_test_plan(plan, kind, &home, marks, Last::Targets(targets, what), self.test_runs.debug_next)
    }

    /// Runs (or debugs) configuration `c` of a test framework as the buttons run tests: with its results, their marks and
    /// Show Difference.
    pub(super) fn run_test_configuration(&mut self, c: Configuration, debug: bool) -> Effect {
        if let Some(why) = self.run_blocked() { return self.run_refused(why); }
        if debug && let Some(why) = self.program_running() { return self.launch_refused(&why); }
        let Some(root) = self.state.project.as_ref().map(|p| p.root().to_path_buf()) else { return self.run_refused("Open a project folder first") };
        let env = run_config::env(c.kind, &self.state.found, self.state.semantics.settings());
        let plan = match run_config::plan(&c, &root, &env) {
            Ok(plan) => plan,
            Err(why) => return self.launch_refused(&why),
        };
        let marks = self.covered(&c, &root);
        // Tests run from the saved files: an unsaved one would run as it was.
        let dirty = self.state.tabs.iter().find(|t| self.state.view(t.id).is_some_and(|v| v.dirty()) && marks.iter().any(|(f, _)| *f == t.source));
        if let Some(tab) = dirty { return self.run_refused(&format!("Save {} first", tab.title())); }
        self.start_test_plan(plan, c.kind, &root, marks, Last::Configuration(Box::new(c)), debug)
    }

    /// The project's test files that `c` runs, each with the test it names: the file its path names (`spec/a_spec.rb:12`),
    /// those in the folder it names, or without a path all those in its own folder.
    fn covered(&self, c: &Configuration, root: &Path) -> Vec<(PathBuf, Option<String>)> {
        let Some(project) = self.state.project.as_ref() else { return Vec::new() };
        let mut path = c.text("path").unwrap_or_default();
        while let Some((file, line)) = path.rsplit_once(':') && line.parse::<u32>().is_ok() { path = file; }
        let Some(rel) = project.relative(&run_config::normal(&root.join(c.cwd.as_deref().unwrap_or_default()).join(path))) else { return Vec::new() };
        let folder = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        project.paths().iter().filter(|p| ***p == *rel || p.starts_with(&folder) && test_framework(p) == Some(c.kind))
            .map(|p| (root.join(&**p), c.text("test").map(str::to_owned))).collect()
    }

    /// Starts `plan`, a run of `kind`'s tests, in the Tests terminal tab: with its results read, under the debugger when
    /// `debug` (`root`: how far up its bundle is looked for), `marks` (files, and the test in each) shown as running, and
    /// `last` what Rerun runs again.
    fn start_test_plan(&mut self, mut plan: crate::test_run::Plan, kind: Kind, root: &Path, marks: Vec<(PathBuf, Option<String>)>, last: Last, debug: bool) -> Effect {
        let Some(tests) = kind.tests else { return self.run_refused(NO_RUNNER) };
        let id = self.test_runs.next_id();
        let (report, note) = match self.test_report_file(id) {
            Ok(report) => (Some(report), None),
            Err(why) => (None, Some(format!("Results and Show Difference are unavailable: {why}"))),
        };
        if let Some(report) = &report { (tests.report)(&mut plan, report); }
        // Debugged, it is the same command under the debugger.
        let debugging = if debug {
            match self.debug_test_plan(kind, plan.clone(), root) {
                Ok((debugged, with, id, socket)) => { plan = debugged; Some((with, id, socket)) }
                Err(why) => return self.run_refused(&why),
            }
        } else { None };
        let program = crate::terminal::Program { program: plan.program, args: plan.args, env: plan.env, cwd: plan.cwd.clone(), label: plan.label.clone() };
        // The run shows in the terminal panel; the keys stay where they were, as in other editors' test runners.
        let keys = self.state.terminal.focused().then(|| self.state.terminal.active().map(|t| (t.id(), t.panel()))).flatten();
        let (terminal, mut effect) = match self.run_in_terminal(program, REUSE, crate::terminal::Panel::Run) {
            Ok(started) => started,
            Err(why) => return self.run_refused(&why),
        };
        match keys {
            None => { self.terminal_command(crate::terminal::Command::Focus(false)); }
            Some((agent, crate::terminal::Panel::Agents)) => { self.terminal_command(crate::terminal::Command::Activate(agent)); }
            Some(_) => {}
        }
        let generation = self.state.terminal.tabs.iter().find(|t| t.id == terminal).map_or(0, |t| t.generation());
        if let Some((with, id, socket)) = debugging { self.debug_test_started(with, id, terminal, generation, plan.label.clone(), socket); }
        self.state.test_results.start(id, marks);
        self.test_runs.last = Some(last);
        self.test_runs.failure = None;
        self.test_runs.run = Some(Run {
            id, terminal, generation, cwd: plan.cwd, reader: report.map(|r| report::Reader::new(r.file)), label: plan.label.clone(),
            counted: Default::default(), finished: false, auto_opened: false,
        });
        self.state.messages.push(match &plan.ruby {
            Some(ruby) => format!("Running {} (Ruby from providers.ruby-lsp: {})", plan.label, ruby.display()),
            None => format!("Running {}", plan.label),
        });
        if let Some(note) = note { self.state.messages.push(note); }
        effect.repaint = true;
        effect
    }

    /// The name of the test a target runs, from an open tab's tests (`None`: the whole file).
    fn target_name(&self, target: &Target) -> Option<String> {
        let line = target.line?;
        let tab = self.state.tabs.iter().find(|t| t.source == target.file)?;
        Some(tab.tests.as_ref()?.starting((line as usize).saturating_sub(1))?.item.name.clone())
    }

    /// Run `id`'s report file in the private folder, and the reporter installed in the cache.
    fn test_report_file(&mut self, id: u64) -> Result<crate::test_run::Report, String> {
        let dir = self.test_runs.private_dir().map_err(|e| e.to_string())?;
        let reporter = match &self.test_runs.reporter {
            Some(path) if path.is_file() => path.clone(),
            _ => {
                std::fs::create_dir_all(&self.index_cache_dir).map_err(|e| e.to_string())?;
                let path = report::install(&self.index_cache_dir).map_err(|e| e.to_string())?;
                self.test_runs.reporter = Some(path.clone());
                path
            }
        };
        let file = dir.join(format!("run-{id}.jsonl"));
        let _ = std::fs::remove_file(&file);
        Ok(crate::test_run::Report { reporter, file })
    }

    pub(super) fn rerun_tests(&mut self, failed: bool) -> Effect {
        let id = if failed { CommandId::RerunFailedTests } else { CommandId::RerunTests };
        if let Some(why) = self.disabled(id) { return self.command(Command::Notice(format!("{}: {why}", id.label()))); }
        if !failed {
            return match self.test_runs.last.clone() {
                Some(Last::Targets(targets, what)) => self.start_tests(targets, None, what),
                Some(Last::Configuration(c)) => self.run_test_configuration(*c, false),
                None => Effect::default(),
            };
        }
        let framework = match &self.test_runs.last {
            Some(Last::Targets(targets, _)) => targets.first().map(|t| t.framework),
            Some(Last::Configuration(c)) => Some(c.kind),
            None => None,
        };
        let failures: Vec<(PathBuf, Entry)> = self.state.test_results.failures().map(|(f, e)| (f.to_path_buf(), e.clone())).collect();
        let mut targets = Vec::new();
        let mut names = Vec::new();
        for (file, entry) in failures {
            let framework = framework.or_else(|| test_framework(&self.project_relative(&file))).unwrap_or(&MINITEST);
            let selector = match entry.name.rsplit_once('#') {
                Some((_, method)) if framework == &MINITEST => Some(Selector::Method(method.to_owned())),
                _ => self.state.tabs.iter().find(|t| t.source == file).and_then(|t| t.tests.as_ref())
                    .and_then(|tests| tests.iter().find(|t| t.item.name == entry.name).map(|t| selector_of(tests, &t))).flatten(),
            };
            targets.push(Target { file, line: Some(entry.line), framework, selector, lines: Vec::new() });
            names.push(Some(entry.name));
        }
        self.start_tests(targets, Some(names), None)
    }

    /// Whether Stop is the running tests': their configuration is the chosen one, or no program runs. Debugged tests are
    /// the debugger's to stop.
    pub(super) fn stop_is_for_tests(&self, program: Option<&run_debug::Active>) -> bool {
        let chosen = matches!(&self.test_runs.last, Some(Last::Configuration(c)) if self.state.run_selected.as_ref() == Some(&c.name));
        self.state.test_results.running() && program.is_none_or(|a| chosen && !a.tests)
    }

    pub(super) fn stop_tests(&mut self) -> Effect {
        let Some(run) = self.test_runs.run.as_ref().filter(|_| self.state.test_results.running()) else {
            return self.command(Command::Notice("Stop Test Run: No test run is in progress".into()));
        };
        let terminal = run.terminal;
        self.terminal_command(crate::terminal::Command::Activate(terminal));
        self.terminal_command(crate::terminal::Command::Stop)
    }

    /// The terminal tab of the run still in progress, and that tab's generation (`None`: the tab is gone).
    pub(super) fn test_run_tab(&self) -> Option<(crate::terminal::Id, Option<u64>)> {
        let run = self.test_runs.run.as_ref().filter(|r| !r.finished)?;
        Some((run.terminal, self.state.terminal.tabs.iter().find(|t| t.id == run.terminal).map(|t| t.generation())))
    }

    /// The test terminal woke: read what the reporter wrote, and finish the run once its program has exited.
    pub(super) fn test_run_wake(&mut self, terminal: crate::terminal::Id) -> Effect {
        let Some(run) = self.test_runs.run.as_mut().filter(|r| r.terminal == terminal && !r.finished) else { return Effect::default() };
        let tab = self.state.terminal.tabs.iter().find(|t| t.id == terminal);
        // Another program in the tab (or the run was replaced): this run ended.
        let exit = match tab {
            Some(t) if t.generation() == run.generation => t.exit(),
            _ => Some(crate::terminal::Exit { code: None, signal: None }),
        };
        let failed_start = tab.is_some_and(|t| t.generation() == run.generation && !t.running() && t.error().is_some());
        let events = match run.reader.as_mut().map(report::Reader::poll) {
            Some(Ok(events)) => events,
            Some(Err(_)) | None => Vec::new(),
        };
        let (id, cwd) = (run.id, run.cwd.clone());
        let mut repaint = false;
        let mut finish = None;
        for event in events {
            match event {
                Event::Start { .. } => {}
                Event::Finish { .. } => {}
                Event::Example(example) => {
                    let file = cwd.join(&example.file);
                    let entry = self.entry_of(id, &file, &cwd, example);
                    if let Some(run) = self.test_runs.run.as_mut() {
                        run.counted.add(entry.outcome);
                        if entry.difference.is_some() && !run.auto_opened && self.state.settings.open_diff_on_mismatch {
                            run.auto_opened = true;
                            self.test_runs.difference = Some((file.clone(), entry.name.clone()));
                        }
                    }
                    self.state.test_results.record(file, entry);
                    repaint = true;
                }
            }
        }
        if exit.is_some() || failed_start {
            finish = self.test_runs.run.as_mut().map(|run| {
                run.finished = true;
                (run.counted, run.label.clone(), run.reader.as_ref().is_some_and(|r| r.capped() || r.oversized() > 0 || r.malformed() > 0))
            });
        }
        if let Some((summary, label, limited)) = finish {
            self.state.test_results.finish(id);
            let ended = exit.map_or_else(|| "did not start".to_owned(), |e| e.to_string());
            let message = if summary.total() == 0 { format!("{label}: no results reported ({ended})") } else { format!("{label}: {summary}") };
            self.state.messages.push(message);
            if limited { self.state.messages.push("Some test results could not be read (too large or malformed); they are not shown".into()); }
            repaint = true;
        }
        Effect { repaint, ..Effect::default() }
    }

    fn entry_of(&self, run: u64, file: &Path, cwd: &Path, example: report::Example) -> Entry {
        // The open tab's name for the test on that line, so its mark finds it however the reporter named it.
        let name = self.state.tabs.iter().find(|t| t.source == file).and_then(|t| t.tests.as_ref())
            .and_then(|tests| tests.starting((example.line as usize).saturating_sub(1)).filter(|t| !t.is_group()).map(|t| t.item.name.clone()))
            .unwrap_or(example.name);
        let outcome = match example.status {
            report::Status::Passed => Outcome::Passed,
            report::Status::Failed => Outcome::Failed,
            report::Status::Error => Outcome::Error,
            report::Status::Pending | report::Status::Skipped => Outcome::Skipped,
        };
        let difference = match (example.kind, example.expected, example.actual) {
            (Some(kind), Some(expected), Some(actual)) => Some(Arc::new(Difference {
                json: kind == report::ValueKind::Json, expected, actual, truncated: example.truncated,
                fixture: example.fixture.map(|f| cwd.join(f)),
            })),
            _ => None,
        };
        let frames = example.backtrace.into_iter().map(|f| Frame { file: cwd.join(f.file), line: f.line, label: f.label }).collect();
        Entry { name, line: example.line, outcome, message: example.message, difference, frames, duration: example.duration, run }
    }

    /// The failure Show Difference shows: the one of the test at the caret, else the last run's first with values.
    fn difference_target(&self) -> Option<&Entry> {
        let results = &self.state.test_results;
        let at_caret = self.state.active().and_then(|tab| {
            let tests = tab.tests.as_ref()?;
            let line = self.caret_line(tab)?;
            let mut test = tests.at(line);
            while let Some(t) = test {
                if let Some(e) = results.entry(&tab.source, &t).filter(|e| e.difference.is_some()) { return Some(e); }
                test = t.item.parent.and_then(|p| tests.get(p as usize));
            }
            None
        });
        at_caret.or_else(|| results.failures().map(|(_, e)| e).find(|e| e.difference.is_some()))
    }

    /// Lenz Diff on the failure's expected and actual values (or, when the expected value came from a project
    /// fixture, on that file against the actual value, so the actual can be taken into it).
    pub fn test_difference_launch(&mut self, exe: &Path, terminal: bool) -> Result<lenz_content::open::Launch, String> {
        let entry = self.difference_target().cloned().ok_or("Show Test Difference: No failed comparison to show")?;
        self.difference_launch_for(&entry, exe, terminal)
    }

    /// A run asked for Lenz Diff to open by itself: the adapter calls [`Session::take_test_difference`].
    pub fn test_difference_pending(&self) -> bool {
        self.test_runs.difference.is_some()
    }

    /// The Lenz Diff a run asked to open by itself (Open Lenz Diff on Test Value Mismatch), once.
    pub fn take_test_difference(&mut self, exe: &Path, terminal: bool) -> Option<Result<lenz_content::open::Launch, String>> {
        let (file, name) = self.test_runs.difference.take()?;
        let entry = self.state.test_results.entries(&file).iter().find(|e| e.name == name)?.clone();
        Some(self.difference_launch_for(&entry, exe, terminal))
    }

    fn difference_launch_for(&mut self, entry: &Entry, exe: &Path, terminal: bool) -> Result<lenz_content::open::Launch, String> {
        const WHAT: &str = "Show Test Difference";
        let difference = entry.difference.as_ref().ok_or("Show Test Difference: No failed comparison to show")?;
        let dir = self.test_runs.private_dir().map_err(|e| format!("{WHAT}: {e}"))?;
        let folder = dir.join(format!("difference-{}", self.test_runs.next_id()));
        std::fs::create_dir(&folder).map_err(|e| format!("Show Test Difference: {e}"))?;
        let extension = if difference.json { "json" } else { "txt" };
        let write = |name: &str, text: &str| -> Result<PathBuf, String> {
            let path = folder.join(format!("{name}.{extension}"));
            std::fs::write(&path, text).map_err(|e| format!("Show Test Difference: {e}"))?;
            Ok(path)
        };
        let actual = write("actual", &with_newline(&difference.actual))?;
        let fixture = difference.fixture.as_ref().filter(|f| f.is_file());
        let expected = match fixture {
            Some(fixture) => fixture.clone(),
            None => write("expected", &with_newline(&difference.expected))?,
        };
        let launch = self.compare_launch_as(WHAT, &expected, &actual, exe, terminal)?;
        let name = &entry.name;
        let what = match fixture {
            Some(f) => format!("Lenz Diff: {} (fixture) and the actual value of “{name}”", f.file_name().map_or_else(|| f.to_string_lossy(), |n| n.to_string_lossy())),
            None => format!("Lenz Diff: expected and actual values of “{name}”"),
        };
        self.state.messages.push(what);
        if difference.truncated { self.state.messages.push("The values were cut at 8 MiB; the difference may continue".into()); }
        Ok(launch)
    }

    pub(super) fn show_test_results(&mut self) -> Effect {
        self.search_seq += 1;
        let root = self.state.project.as_ref().map(|p| (p.root().to_path_buf(), p.generation()));
        let mut results = self.new_results(self.search_seq, ResultsKind::Tests, String::new(), Scope::Project, root, 0, false);
        let project_root = self.state.project.as_ref().map(|p| p.root().to_path_buf());
        let shown = |path: &Path| -> Arc<str> {
            project_root.as_deref().and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path).to_string_lossy().into_owned().into()
        };
        let mut files: Vec<&Path> = self.state.test_results.files().collect();
        files.sort();
        let mut counts = crate::test_results::Summary::default();
        for file in files {
            let path = shown(file);
            let stale = if self.state.test_results.stale(file) { " [file changed since]" } else { "" };
            let mut entries: Vec<&Entry> = self.state.test_results.entries(file).iter().collect();
            entries.sort_by_key(|e| e.line);
            for e in entries {
                counts.add(e.outcome);
                let mark = crate::test_results::Mark::Ended(e.outcome).glyph();
                let message = e.message.as_deref().and_then(|m| m.lines().find(|l| !l.trim().is_empty())).map(|m| format!(" — {}", m.trim())).unwrap_or_default();
                let line = (e.line as usize).saturating_sub(1);
                results.hits.push(search::Hit { path: path.clone(), line, range: 0..0, text: format!("{mark} {}{message}{stale}", e.name).into(), decl: None, origin: None });
                if e.outcome.failed() {
                    for f in e.frames.iter().filter(|f| f.file != file || f.line != e.line) {
                        let label = if f.label.is_empty() { String::new() } else { format!(" in {}", f.label) };
                        results.hits.push(search::Hit { path: shown(&f.file), line: (f.line as usize).saturating_sub(1), range: 0..0,
                            text: format!("  ↳ {}{label} (from “{}”)", f.line, e.name).into(), decl: None, origin: None });
                    }
                }
            }
        }
        results.provider = Some(match (&self.test_runs.run, self.state.test_results.running()) {
            (Some(run), true) => format!("{}: running; {counts} so far", run.label),
            (Some(run), false) => format!("{}: {counts}", run.label),
            (None, _) => counts.to_string(),
        });
        results.done = true;
        results.rebuild_rows();
        self.replace_results(results);
        Effect { repaint: true, ..Effect::default() }
    }

    /// Go to Test's equally good candidates for `rel`, listed to choose among.
    pub(super) fn show_counterparts(&mut self, rel: &str, candidates: &[String]) {
        self.search_seq += 1;
        let root = self.state.project.as_ref().map(|p| (p.root().to_path_buf(), p.generation()));
        let name = rel.rsplit('/').next().unwrap_or(rel).to_owned();
        let mut results = self.new_results(self.search_seq, ResultsKind::Counterparts, name, Scope::Project, root, 0, false);
        for c in candidates {
            results.hits.push(search::Hit { path: c.as_str().into(), line: 0, range: 0..0, text: c.as_str().into(), decl: None, origin: None });
        }
        results.done = true;
        results.rebuild_rows();
        self.replace_results(results);
    }

    /// The next (or previous) failure of the last run: its file opens at the failing line.
    pub(super) fn step_failure(&mut self, forward: bool) -> Effect {
        let failures: Vec<(PathBuf, u32)> = self.state.test_results.failures().map(|(f, e)| (f.to_path_buf(), e.failure_line(f))).collect();
        if failures.is_empty() { return self.command(Command::Notice("No test failures".into())); }
        let n = failures.len();
        let index = match (self.test_runs.failure, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.test_runs.failure = Some(index);
        let Some((file, line)) = failures.get(index).cloned() else { return Effect::default() };
        let effect = self.command(Command::OpenAt { path: file, at: lenz_content::goto::LineColumn { line, column: None } });
        self.state.messages.push(format!("Failure {} of {n}", index + 1));
        effect
    }

    /// Run Tests for Local Changes / Branch Changes: the changed tests whole, and the tests of changed sources.
    /// Git runs off the UI thread; [`Session::changed_files_found`] starts the run.
    pub(super) fn run_changed_tests(&mut self, branch: bool) -> Effect {
        let id = if branch { CommandId::RunBranchChangesTests } else { CommandId::RunLocalChangesTests };
        if let Some(why) = self.disabled(id) { return self.command(Command::Notice(format!("{}: {why}", id.label()))); }
        let Some(project) = self.state.project.as_ref() else { return Effect::default() };
        let root = project.root().to_path_buf();
        let request = self.test_runs.next_id();
        self.test_runs.changed_request = Some(request);
        let (tx, bases) = (self.tx.clone(), self.branch_bases.clone());
        self.jobs.submit(Priority::Visible, move || {
            let result = changed_files(&root, branch, &bases);
            let _ = tx.send_blocking(Completion::ChangedFiles { request, root, branch, result });
        });
        self.state.messages.push(format!("{}: finding changed files…", id.label()));
        Effect { repaint: true, ..Effect::default() }
    }

    pub(super) fn changed_files_found(&mut self, request: u64, root: &Path, branch: bool, result: Result<(Vec<String>, Option<String>), String>) -> Effect {
        // Only the latest request, for the project still open.
        if self.test_runs.changed_request != Some(request) { return Effect::default(); }
        self.test_runs.changed_request = None;
        let id = if branch { CommandId::RunBranchChangesTests } else { CommandId::RunLocalChangesTests };
        let Some(project) = self.state.project.as_ref().filter(|p| p.root() == root) else { return Effect::default() };
        let changed = match result {
            Ok((changed, gone)) => {
                if let Some(gone) = gone { self.state.messages.push(format!("{}: {gone} no longer exists; using the default base", id.label())); }
                changed
            }
            Err(why) => return self.command(Command::Notice(format!("{}: {why}", id.label()))),
        };
        let paths = project.paths();
        let mut files: Vec<(String, Kind)> = Vec::new();
        for rel in changed.iter().filter(|r| runs_tests(Path::new(r))) {
            // A changed test runs whole; a changed source runs its test. Test support (helpers, factories) runs none.
            let test = match test_framework(rel) {
                Some(framework) => Some((rel.clone(), framework)),
                None if crate::test_scaffold::is_test_path(rel) => None,
                None => crate::relevant::counterparts(rel, paths.iter().map(|p| &**p)).ok()
                    .and_then(|c| c.candidates.into_iter().next())
                    .and_then(|t| test_framework(&t).map(|f| (t, f))),
            };
            if let Some(test) = test.filter(|(t, _)| project.has_file(t) && !files.iter().any(|(f, _)| f == t)) { files.push(test); }
        }
        if files.is_empty() { return self.command(Command::Notice(format!("{}: no changed tests, or tests of changed files", id.label()))); }
        // One run takes one framework in one project: the largest group; the others are named.
        let mut groups = by_home(root, files).into_iter();
        let Some(((_, framework), chosen)) = groups.next() else { return Effect::default() };
        let targets = chosen.iter().map(|rel| Target::whole(root.join(rel), framework)).collect();
        let effect = self.start_tests(targets, None, None);
        let (mut left, mut names) = (0, Vec::new());
        for ((home, framework), files) in groups {
            left += files.len();
            let home = home.strip_prefix(root).ok().filter(|h| !h.as_os_str().is_empty()).unwrap_or(Path::new("."));
            names.push(format!("{} ({})", home.display(), framework.label));
        }
        if left > 0 {
            let (files, them) = if left == 1 { ("file", "it") } else { ("files", "them") };
            self.state.messages.push(format!("{left} test {files} not run with them: {}; run {them} separately", names.join(", ")));
        }
        effect
    }

    /// The Changed watcher saw `paths` change: results of tests in them become stale.
    pub(super) fn tests_changed(&mut self, paths: &std::collections::BTreeSet<PathBuf>, overflow: bool) {
        let files: Vec<PathBuf> = self.state.test_results.files().filter(|f| overflow || paths.contains(*f)).map(Path::to_path_buf).collect();
        for file in files { self.state.test_results.changed(&file); }
    }
}

/// Test files of the project at `root` by what one run takes, a framework in one project: the most files first, then by
/// path.
fn by_home(root: &Path, files: Vec<(String, Kind)>) -> Vec<((PathBuf, Kind), Vec<String>)> {
    // Looked up on disk once per folder.
    let mut homes: std::collections::HashMap<(String, &str), PathBuf> = std::collections::HashMap::new();
    let mut groups: Vec<((PathBuf, Kind), Vec<String>)> = Vec::new();
    for (path, kind) in files {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder).to_owned();
        let home = homes.entry((folder, kind.id)).or_insert_with(|| kind.tests.map_or_else(|| root.to_path_buf(), |t| (t.home)(&root.join(&path), Some(root)))).clone();
        match groups.iter_mut().find(|((h, k), _)| *h == home && *k == kind) {
            Some((_, files)) => files.push(path),
            None => groups.push(((home, kind), vec![path])),
        }
    }
    groups.sort_by(|(_, a), (_, b)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    groups
}

/// Files changed in the worktree at `root` (against HEAD, untracked included), and with `branch` also what the branch
/// changed since it split from its base; relative to `root`. Git lists them NUL-separated, so no name is quoted.
fn changed_files(root: &Path, branch: bool, bases: &lenz_content::branch_bases::BranchBases) -> Result<(Vec<String>, Option<String>), String> {
    let mut files = std::collections::BTreeSet::new();
    let mut add = |args: &[&str]| -> Result<(), String> {
        let out = lenz_content::git::run(root, args)?;
        files.extend(out.split(|&b| b == 0).filter(|n| !n.is_empty()).map(|n| String::from_utf8_lossy(n).into_owned()));
        Ok(())
    };
    add(&["diff", "-z", "--name-only", "--relative", "HEAD"])?;
    add(&["ls-files", "-z", "--others", "--exclude-standard"])?;
    let mut gone = None;
    if branch {
        // the base Show Branch Changes counts from: chosen in Lenz Diff, else main or master
        let current = lenz_content::branches::git_dir(root).ok().and_then(|gd| lenz_content::branches::head(root, &gd))
            .and_then(|h| h.branch).map_or_else(|| "HEAD".into(), |b| format!("refs/heads/{b}"));
        let (base, was) = lenz_content::branch_bases::branch_base(root, &current, None, bases);
        gone = was;
        let fork = lenz_content::branches::merge_base(root, &base?.name, "HEAD")?;
        add(&["diff", "-z", "--name-only", "--relative", &fork, "HEAD"])?;
    }
    Ok((files.into_iter().collect(), gone))
}

fn with_newline(text: &str) -> String {
    if text.ends_with('\n') { text.to_owned() } else { format!("{text}\n") }
}

/// The runner of the tests in `tests` (file `rel`).
fn framework_of(tests: &TabTests, rel: &str) -> Kind {
    let style = tests.get(0).map_or(lenz_content::highlight::TestStyle::Spec, |t| t.item.style);
    ruby_framework(style, rel)
}

fn target_of(file: &Path, rel: &str, tests: &TabTests, test: &Test<'_>) -> Target {
    let framework = ruby_framework(test.item.style, rel);
    let mut lines = Vec::new();
    if test.is_group() {
        // The tests it holds; a group holding every test in the file runs the file itself.
        let leaves: Vec<Test<'_>> = tests.iter().filter(|t| !t.is_group()).collect();
        let held: Vec<u32> = leaves.iter().filter(|t| tests.holds(test.index, t)).map(|t| t.first_line as u32 + 1).collect();
        if !held.is_empty() && held.len() == leaves.len() && !tests.limited() {
            return Target::whole(file.to_path_buf(), framework);
        }
        lines = held;
    }
    let selector = (framework == &MINITEST).then(|| selector_of(tests, test)).flatten();
    Target { file: file.to_path_buf(), line: Some(test.first_line as u32 + 1), framework, selector, lines }
}

/// What plain Minitest filters `test` by.
fn selector_of(tests: &TabTests, test: &Test<'_>) -> Option<Selector> {
    use lenz_content::highlight::TestStyle;
    // A spec block's name less its parent's: the reporter's names join them with spaces.
    let own = |t: &Test<'_>| -> String {
        let parent = t.item.parent.and_then(|p| tests.get(p as usize));
        parent.map_or(t.item.name.as_str(), |p| t.item.name.strip_prefix(p.item.name.as_str()).unwrap_or(&t.item.name).trim_start()).to_owned()
    };
    match (test.item.style, test.is_group()) {
        (TestStyle::Unit, false) => test.item.method.clone().map(Selector::Method),
        (TestStyle::Unit, true) => Some(Selector::Class(test.item.name.clone())),
        (TestStyle::Spec, false) => Some(Selector::Example(own(test))),
        (TestStyle::Spec, true) => {
            // Nested `describe`s name nested classes: `Calc::Adding`.
            let mut names = vec![];
            let mut at = Some(*test);
            while let Some(t) = at {
                names.push(own(&t));
                at = t.item.parent.and_then(|p| tests.get(p as usize));
            }
            names.reverse();
            Some(Selector::Class(names.join("::")))
        }
    }
}
