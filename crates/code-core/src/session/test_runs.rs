//! Running Ruby tests: the run commands, the run in its own terminal tab, the results its reporter writes, Show
//! Difference and failure navigation. The command line comes from [`crate::test_run`]; results live in
//! [`crate::test_results`] on the state the adapters draw.

use super::*;
use crate::test_items::{Framework, TabTests, Test};
use crate::test_report::{self as report, Event};
use crate::test_results::{Difference, Entry, Frame, Outcome};
use crate::test_run::{Runners, Selector, Target};

/// The terminal tab test runs reuse.
const REUSE: &str = "lenz-tests";

#[derive(Default)]
pub(super) struct TestRuns {
    next: u64,
    run: Option<Run>,
    /// The last run's targets and framework, for Rerun.
    last: Option<(Vec<Target>, Option<PathBuf>)>,
    dir: Option<PrivateDir>,
    reporter: Option<PathBuf>,
    /// Lenz Diff opens for this failure (file, name) when the adapter next asks.
    difference: Option<(PathBuf, String)>,
    /// The failure Next / Previous Failure last showed (an index into the last run's failures).
    failure: Option<usize>,
    /// The Run Tests for Changes request whose files are awaited.
    changed_request: Option<u64>,
}

struct Run {
    id: u64,
    terminal: crate::terminal::Id,
    generation: u64,
    cwd: PathBuf,
    reader: Option<report::Reader>,
    label: String,
    counted: crate::test_results::Summary,
    finished: Option<crate::test_results::Summary>,
    auto_opened: bool,
}

/// A folder only this user can read, removed when Lenz exits: report files and Show Difference's values.
struct PrivateDir(PathBuf);

impl PrivateDir {
    fn new() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let base = std::env::temp_dir();
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let mut last = None;
        for attempt in 0..8u32 {
            let dir = base.join(format!("lenz-tests-{}-{nanos:x}-{attempt}", std::process::id()));
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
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
    /// The whole active file (or, for a Ruby source file, its test).
    File,
    /// The explorer's highlighted Ruby file, as [`RunScope::File`] would run it.
    Explorer,
}

impl State {
    pub fn test_results(&self) -> &crate::test_results::TestResults {
        &self.test_results
    }

    /// The run controls a tab shows on lines `rows`: one per line with a test, with the test's last result.
    pub fn test_controls(&self, tab: TabId, rows: std::ops::Range<usize>) -> Vec<crate::test_results::Control> {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab) else { return Vec::new() };
        let Some(tests) = t.tests.as_ref().filter(|tests| !tests.is_empty()) else { return Vec::new() };
        self.test_results.controls(&t.source, tests, rows)
    }

    /// What the run control on `line` of a tab says when pointed at (or the caret is on its line).
    pub fn test_control_tooltip(&self, tab: TabId, line: usize) -> Option<String> {
        let t = self.tabs.iter().find(|t| t.id == tab)?;
        self.test_results.tooltip(&t.source, t.tests.as_ref()?, line)
    }

    /// Whether a tab shows run controls on any line: a view reserves their gutter column only then, so other files'
    /// text never moves. Cheap enough to ask on every layout.
    pub fn has_test_controls(&self, tab: TabId) -> bool {
        self.tabs.iter().find(|t| t.id == tab).and_then(|t| t.tests.as_ref()).is_some_and(|tests| !tests.is_empty())
    }

    /// Whether to open Lenz Diff by itself for a run's first value mismatch.
    pub fn open_diff_on_mismatch(&self) -> bool {
        self.settings.open_diff_on_mismatch
    }
}

impl Session {
    pub(super) fn tests_of<'a>(&self, tab: &'a Tab) -> Option<&'a TabTests> {
        tab.tests.as_ref()
    }

    /// The 0-based line of `tab`'s caret.
    pub(super) fn caret_line(&self, tab: &Tab) -> Option<usize> {
        let doc = self.state.source(tab.id)?;
        let at = tab.selection().map_or_else(|| doc.reader_line_range(tab.top_line.min(doc.line_count().saturating_sub(1))).start, |s| s.head);
        Some(doc.line_of(at))
    }

    /// Why the active file's tests cannot run now.
    fn test_file_disabled(&self) -> Option<&'static str> {
        if !cfg!(unix) { return Some("Integrated terminals are currently supported on Linux and macOS"); }
        let Some(tab) = self.state.active() else { return Some("No file is open") };
        if tab.untitled() { return Some("Save the file first"); }
        if self.state.view(tab.id).is_some_and(|v| v.dirty()) { return Some("Save the file first"); }
        if self.state.test_results.running() { return Some("A test run is in progress"); }
        None
    }

    /// Whether a tab's menus offer running tests: a Ruby file with tests, or one in the open project (a source file
    /// runs its test). A scratch file outside the project gets none.
    pub(super) fn offers_test_runs(&self, tab: &Tab) -> bool {
        tab.source.extension().is_some_and(|e| e == "rb")
            && (self.tests_of(tab).is_some_and(|t| !t.is_empty()) || self.state.project.as_ref().is_some_and(|p| p.relative(&tab.source).is_some_and(|rel| p.has_file(&rel))))
    }

    pub(super) fn test_disabled(&self, id: CommandId) -> Option<&'static str> {
        let has_tests = || self.state.active().and_then(|t| self.tests_of(t)).is_some_and(|t| !t.is_empty());
        match id {
            CommandId::RunTestAtCaret => self.test_file_disabled().or_else(|| {
                let tab = self.state.active()?;
                let Some(tests) = self.tests_of(tab).filter(|t| !t.is_empty()) else { return Some("Not a Ruby test file") };
                let line = self.caret_line(tab)?;
                tests.at(line).is_none().then_some("No test at the caret")
            }),
            CommandId::RunTestsInFile => self.test_file_disabled().or_else(|| {
                if has_tests() { return None; }
                let tab = self.state.active()?;
                if !tab.source.to_string_lossy().ends_with(".rb") { return Some("Not a Ruby file"); }
                // A source file runs its test, found when the command runs.
                let Some(rel) = self.state.project.as_ref().and_then(|p| p.relative(&tab.source)) else { return Some("Open the file's project folder first") };
                crate::test_scaffold::is_test_path(&rel).then_some("No tests in this file")
            }),
            CommandId::RunExplorerTests => {
                let path = self.explorer_path();
                let Some(path) = path.filter(|p| p.is_file()) else { return Some("Highlight a Ruby file in the explorer") };
                if path.extension().is_none_or(|e| e != "rb") { return Some("Not a Ruby file"); }
                if self.state.tabs.iter().any(|t| t.source == path && self.state.view(t.id).is_some_and(|v| v.dirty())) { return Some("Save the file first"); }
                if self.state.test_results.running() { return Some("A test run is in progress"); }
                if !cfg!(unix) { return Some("Integrated terminals are currently supported on Linux and macOS"); }
                None
            }
            CommandId::RerunTests => if self.test_runs.last.is_none() { Some("No test run yet") }
                else if self.state.test_results.running() { Some("A test run is in progress") } else { None },
            CommandId::RerunFailedTests => if self.state.test_results.running() { Some("A test run is in progress") }
                else if self.state.test_results.failures().next().is_none() { Some("No failed tests in the last run") } else { None },
            CommandId::StopTestRun => (!self.state.test_results.running()).then_some("No test run is in progress"),
            CommandId::ShowTestDifference => self.difference_target().is_none().then_some("No failed comparison to show"),
            CommandId::ShowTestResults => (self.test_runs.last.is_none() && self.state.test_results.files().next().is_none()).then_some("No test run yet"),
            CommandId::NextTestFailure | CommandId::PreviousTestFailure => self.state.test_results.failures().next().is_none().then_some("No test failures"),
            CommandId::RunLocalChangesTests | CommandId::RunBranchChangesTests => {
                if !cfg!(unix) { return Some("Integrated terminals are currently supported on Linux and macOS"); }
                if self.state.project.is_none() { return Some("No folder is open"); }
                if self.state.test_results.running() { return Some("A test run is in progress"); }
                None
            }
            _ => None,
        }
    }

    pub(super) fn run_tests(&mut self, scope: RunScope) -> Effect {
        let id = match scope { RunScope::Caret | RunScope::Line(_) => CommandId::RunTestAtCaret, RunScope::File => CommandId::RunTestsInFile, RunScope::Explorer => CommandId::RunExplorerTests };
        let refusal = match scope {
            RunScope::Line(_) => self.test_file_disabled(),
            _ => self.disabled(id),
        };
        if let Some(why) = refusal { return self.command(Command::Notice(format!("Run Tests: {why}"))); }
        if scope == RunScope::Explorer {
            let Some(file) = self.explorer_path() else { return Effect::default() };
            let rel = self.state.project.as_ref().and_then(|p| p.relative(&file)).map_or_else(|| file.to_string_lossy().into_owned(), |r| r.to_string());
            // An open test file's parse names its runner; otherwise its place does.
            let open = self.state.tabs.iter().find(|t| t.source == file).and_then(|t| self.tests_of(t)).filter(|t| !t.is_empty());
            let target = if let Some(tests) = open {
                Ok(Target { file, line: None, framework: framework_of(tests, &rel), selector: None, lines: Vec::new() })
            } else if crate::test_scaffold::is_test_path(&rel) {
                Ok(Target { file, line: None, framework: Framework::of(lenz_content::highlight::TestStyle::Spec, &rel), selector: None, lines: Vec::new() })
            } else {
                self.subject_test(&rel)
            };
            return match target {
                Ok(target) => self.start_tests(vec![target], None),
                Err(why) => self.command(Command::Notice(format!("Run Tests: {why}"))),
            };
        }
        let Some(tab) = self.state.active() else { return Effect::default() };
        let file = tab.source.clone();
        let rel: String = self.state.project.as_ref().and_then(|p| p.relative(&file)).map_or_else(|| file.to_string_lossy().into_owned(), |r| r.to_string());
        let tests = self.tests_of(tab).filter(|t| !t.is_empty()).cloned();
        let target = match (scope, &tests) {
            (RunScope::File, Some(tests)) => Ok(Target { file, line: None, framework: framework_of(tests, &rel), selector: None, lines: Vec::new() }),
            (RunScope::File, None) => self.subject_test(&rel),
            (RunScope::Caret, Some(tests)) => {
                let line = self.caret_line(tab).unwrap_or(0);
                tests.at(line).map(|t| target_of(&file, &rel, tests, &t)).ok_or_else(|| "No test at the caret".to_owned())
            }
            (RunScope::Line(line), Some(tests)) => tests.starting(line).map(|t| target_of(&file, &rel, tests, &t)).ok_or_else(|| "No test on that line".to_owned()),
            (RunScope::Explorer, _) => return Effect::default(),
            (_, None) => Err("Not a Ruby test file".to_owned()),
        };
        match target {
            Ok(target) => self.start_tests(vec![target], None),
            Err(why) => self.command(Command::Notice(format!("Run Tests: {why}"))),
        }
    }

    /// A Ruby source file's test, as Go to Test finds it.
    fn subject_test(&self, rel: &str) -> Result<Target, String> {
        let project = self.state.project.as_ref().ok_or("Open the file's project folder first")?;
        let paths = project.paths();
        let found = crate::relevant::counterparts(rel, paths.iter().map(|p| &**p))?;
        let test = found.candidates.first().ok_or("No test found")?;
        let framework = if test.ends_with("_spec.rb") { Framework::RSpec } else { Framework::Minitest };
        Ok(Target { file: project.root().join(test), line: None, framework, selector: None, lines: Vec::new() })
    }

    /// Starts `targets` (one framework) in the Tests terminal tab. `names` are the tests' names for their marks
    /// (`None`: from the targets' items).
    pub(super) fn start_tests(&mut self, targets: Vec<Target>, names: Option<Vec<Option<String>>>) -> Effect {
        if let Some(why) = self.state.test_results.running().then_some("A test run is in progress") {
            return self.command(Command::Notice(format!("Run Tests: {why}")));
        }
        let Some(first) = targets.first() else { return self.command(Command::Notice("Run Tests: No tests to run".into())) };
        let stop = self.state.project.as_ref().map(|p| p.root().to_path_buf());
        let runners = Runners::of(&first.file, stop.as_deref());
        let (report, note) = match self.test_report_file() {
            Ok(report) => (Some(report), None),
            Err(why) => (None, Some(format!("Results and Show Difference are unavailable: {why}"))),
        };
        let plan = match crate::test_run::plan(&runners, &targets, report.as_ref()) {
            Ok(plan) => plan,
            Err(why) => return self.command(Command::Notice(format!("Run Tests: {why}"))),
        };
        let program = crate::terminal::Program { program: plan.program, args: plan.args, env: plan.env, cwd: plan.cwd.clone(), label: plan.label.clone() };
        // The run shows in the terminal panel; the keys stay where they were, as in other editors' test runners.
        let editing = !self.state.terminal.focused();
        let (terminal, mut effect) = match self.run_in_terminal(program, REUSE) {
            Ok(started) => started,
            Err(why) => return self.command(Command::Notice(format!("Run Tests: {why}"))),
        };
        if editing { self.terminal_command(crate::terminal::Command::Focus(false)); }
        let generation = self.state.terminal.tabs.iter().find(|t| t.id == terminal).map_or(0, |t| t.generation());
        self.test_runs.next += 1;
        let id = self.test_runs.next;
        let names = names.unwrap_or_else(|| targets.iter().map(|t| self.target_name(t)).collect());
        let marks = targets.iter().zip(names).map(|(t, name)| (t.file.clone(), name)).collect();
        self.state.test_results.start(id, marks);
        self.test_runs.last = Some((targets, report.as_ref().map(|r| r.file.clone())));
        self.test_runs.failure = None;
        self.test_runs.run = Some(Run {
            id, terminal, generation, cwd: plan.cwd, reader: report.map(|r| report::Reader::new(r.file)), label: plan.label.clone(),
            counted: Default::default(), finished: None, auto_opened: false,
        });
        self.state.messages.push(format!("Running {}", plan.label));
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

    /// A new report file in the private folder, and the reporter installed in the cache.
    fn test_report_file(&mut self) -> Result<crate::test_run::Report, String> {
        if self.test_runs.dir.is_none() { self.test_runs.dir = Some(PrivateDir::new().map_err(|e| e.to_string())?); }
        let dir = self.test_runs.dir.as_ref().map(|d| d.0.clone()).unwrap_or_default();
        let reporter = match &self.test_runs.reporter {
            Some(path) if path.is_file() => path.clone(),
            _ => {
                std::fs::create_dir_all(&self.index_cache_dir).map_err(|e| e.to_string())?;
                let path = report::install(&self.index_cache_dir).map_err(|e| e.to_string())?;
                self.test_runs.reporter = Some(path.clone());
                path
            }
        };
        let file = dir.join(format!("run-{}.jsonl", self.test_runs.next + 1));
        let _ = std::fs::remove_file(&file);
        Ok(crate::test_run::Report { reporter, file })
    }

    pub(super) fn rerun_tests(&mut self, failed: bool) -> Effect {
        let id = if failed { CommandId::RerunFailedTests } else { CommandId::RerunTests };
        if let Some(why) = self.disabled(id) { return self.command(Command::Notice(format!("{}: {why}", id.label()))); }
        if !failed {
            let Some((targets, _)) = self.test_runs.last.clone() else { return Effect::default() };
            return self.start_tests(targets, None);
        }
        let framework = self.test_runs.last.as_ref().and_then(|(t, _)| t.first()).map(|t| t.framework);
        let failures: Vec<(PathBuf, Entry)> = self.state.test_results.failures().map(|(f, e)| (f.to_path_buf(), e.clone())).collect();
        let mut targets = Vec::new();
        let mut names = Vec::new();
        for (file, entry) in failures {
            let framework = framework.unwrap_or(if file.to_string_lossy().ends_with("_spec.rb") { Framework::RSpec } else { Framework::Minitest });
            let selector = match entry.name.rsplit_once('#') {
                Some((_, method)) if framework == Framework::Minitest => Some(Selector::Method(method.to_owned())),
                _ => self.state.tabs.iter().find(|t| t.source == file).and_then(|t| t.tests.as_ref())
                    .and_then(|tests| tests.iter().find(|t| t.item.name == entry.name).map(|t| selector_of(tests, &t))).flatten(),
            };
            targets.push(Target { file, line: Some(entry.line), framework, selector, lines: Vec::new() });
            names.push(Some(entry.name));
        }
        self.start_tests(targets, Some(names))
    }

    pub(super) fn stop_tests(&mut self) -> Effect {
        let Some(run) = self.test_runs.run.as_ref().filter(|_| self.state.test_results.running()) else {
            return self.command(Command::Notice("Stop Test Run: No test run is in progress".into()));
        };
        let terminal = run.terminal;
        self.terminal_command(crate::terminal::Command::Activate(terminal));
        self.terminal_command(crate::terminal::Command::Stop)
    }

    /// The terminal tab of the run still in progress.
    pub(super) fn test_run_terminal(&self) -> Option<crate::terminal::Id> {
        self.test_runs.run.as_ref().filter(|r| r.finished.is_none()).map(|r| r.terminal)
    }

    /// The test terminal woke: read what the reporter wrote, and finish the run once its program has exited.
    pub(super) fn test_run_wake(&mut self, terminal: crate::terminal::Id) -> Effect {
        let Some(run) = self.test_runs.run.as_mut().filter(|r| r.terminal == terminal && r.finished.is_none()) else { return Effect::default() };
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
                        match entry.outcome {
                            Outcome::Passed => run.counted.passed += 1,
                            Outcome::Failed | Outcome::Error => run.counted.failed += 1,
                            Outcome::Skipped => run.counted.skipped += 1,
                        }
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
                let summary = run.counted;
                run.finished = Some(summary);
                (summary, run.label.clone(), run.reader.as_ref().is_some_and(|r| r.capped() || r.oversized() > 0 || r.malformed() > 0))
            });
        }
        if let Some((summary, label, limited)) = finish {
            self.state.test_results.finish(id);
            let ended = exit.map_or_else(|| "did not start".to_owned(), |e| e.to_string());
            let counted = summary.passed + summary.failed + summary.skipped;
            let message = if counted == 0 { format!("{label}: no results reported ({ended})") } else { format!("{label}: {summary}") };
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
    fn difference_target(&self) -> Option<(PathBuf, Entry)> {
        let results = &self.state.test_results;
        let at_caret = self.state.active().and_then(|tab| {
            let tests = tab.tests.as_ref()?;
            let line = self.caret_line(tab)?;
            let mut test = tests.at(line);
            while let Some(t) = test {
                if let Some(e) = results.entry(&tab.source, &t).filter(|e| e.difference.is_some()) { return Some((tab.source.clone(), e.clone())); }
                test = t.item.parent.and_then(|p| tests.get(p as usize));
            }
            None
        });
        at_caret.or_else(|| results.failures().find(|(_, e)| e.difference.is_some()).map(|(f, e)| (f.to_path_buf(), e.clone())))
    }

    /// Lenz Diff on the failure's expected and actual values (or, when the expected value came from a project
    /// fixture, on that file against the actual value, so the actual can be taken into it).
    pub fn test_difference_launch(&mut self, exe: &Path, terminal: bool) -> Result<lenz_content::open::Launch, String> {
        let (file, entry) = self.difference_target().ok_or("Show Test Difference: No failed comparison to show")?;
        self.difference_launch_for(&file, &entry, exe, terminal)
    }

    /// A run asked for Lenz Diff to open by itself: the adapter calls [`Session::take_test_difference`].
    pub fn test_difference_pending(&self) -> bool {
        self.test_runs.difference.is_some()
    }

    /// The Lenz Diff a run asked to open by itself (Open Lenz Diff on Test Value Mismatch), once.
    pub fn take_test_difference(&mut self, exe: &Path, terminal: bool) -> Option<Result<lenz_content::open::Launch, String>> {
        let (file, name) = self.test_runs.difference.take()?;
        let entry = self.state.test_results.entries(&file).iter().find(|e| e.name == name)?.clone();
        Some(self.difference_launch_for(&file, &entry, exe, terminal))
    }

    fn difference_launch_for(&mut self, file: &Path, entry: &Entry, exe: &Path, terminal: bool) -> Result<lenz_content::open::Launch, String> {
        let difference = entry.difference.as_ref().ok_or("Show Test Difference: No failed comparison to show")?;
        if self.test_runs.dir.is_none() { self.test_runs.dir = Some(PrivateDir::new().map_err(|e| format!("Show Test Difference: {e}"))?); }
        let dir = self.test_runs.dir.as_ref().map(|d| d.0.clone()).unwrap_or_default();
        self.test_runs.next += 1;
        let folder = dir.join(format!("difference-{}", self.test_runs.next));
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
        let launch = self.compare_launch(&expected, &actual, exe, terminal).map_err(|e| e.replacen("Compare With:", "Show Test Difference:", 1))?;
        let name = &entry.name;
        let what = match fixture {
            Some(f) => format!("Lenz Diff: {} (fixture) and the actual value of “{name}”", f.file_name().map_or_else(|| f.to_string_lossy(), |n| n.to_string_lossy())),
            None => format!("Lenz Diff: expected and actual values of “{name}”"),
        };
        self.state.messages.push(what);
        if difference.truncated { self.state.messages.push("The values were cut at 8 MiB; the difference may continue".into()); }
        let _ = file;
        Ok(launch)
    }

    pub(super) fn show_test_results(&mut self) -> Effect {
        self.search_seq += 1;
        let root = self.state.project.as_ref().map(|p| (p.root().to_path_buf(), p.generation()));
        let mut results = self.new_results(self.search_seq, ResultsKind::Tests, String::new(), Scope::Project, root, 0, false);
        let shown = |path: &Path| -> Arc<str> {
            results_path(results_root(&self.state), path)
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
                match e.outcome { Outcome::Passed => counts.passed += 1, Outcome::Failed | Outcome::Error => counts.failed += 1, Outcome::Skipped => counts.skipped += 1 }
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

    /// Run Tests for Local Changes / Branch Changes: the changed tests whole, and the tests of changed Ruby sources.
    /// Git runs off the UI thread; [`Session::changed_files_found`] starts the run.
    pub(super) fn run_changed_tests(&mut self, branch: bool) -> Effect {
        let id = if branch { CommandId::RunBranchChangesTests } else { CommandId::RunLocalChangesTests };
        if let Some(why) = self.disabled(id) { return self.command(Command::Notice(format!("{}: {why}", id.label()))); }
        let Some(project) = self.state.project.as_ref() else { return Effect::default() };
        let root = project.root().to_path_buf();
        self.test_runs.next += 1;
        let request = self.test_runs.next;
        self.test_runs.changed_request = Some(request);
        let tx = self.tx.clone();
        self.jobs.submit(Priority::Visible, move || {
            let result = changed_files(&root, branch);
            let _ = tx.send_blocking(Completion::ChangedFiles { request, root, branch, result });
        });
        self.state.messages.push(format!("{}: finding changed files…", id.label()));
        Effect { repaint: true, ..Effect::default() }
    }

    pub(super) fn changed_files_found(&mut self, request: u64, root: &Path, branch: bool, result: Result<Vec<String>, String>) -> Effect {
        // Only the latest request, for the project still open.
        if self.test_runs.changed_request != Some(request) { return Effect::default(); }
        self.test_runs.changed_request = None;
        let id = if branch { CommandId::RunBranchChangesTests } else { CommandId::RunLocalChangesTests };
        let Some(project) = self.state.project.as_ref().filter(|p| p.root() == root) else { return Effect::default() };
        let changed = match result {
            Ok(changed) => changed,
            Err(why) => return self.command(Command::Notice(format!("{}: {why}", id.label()))),
        };
        let paths = project.paths();
        let listed = |rel: &str| paths.iter().any(|p| &**p == rel);
        let mut files: Vec<String> = Vec::new();
        for rel in changed.iter().filter(|r| r.ends_with(".rb")) {
            let test = if crate::test_scaffold::is_test_path(rel) {
                (rel.ends_with("_spec.rb") || rel.ends_with("_test.rb") || rel.rsplit('/').next().is_some_and(|n| n.starts_with("test_"))).then(|| rel.clone())
            } else {
                crate::relevant::counterparts(rel, paths.iter().map(|p| &**p)).ok().and_then(|c| c.candidates.into_iter().next())
            };
            if let Some(test) = test.filter(|t| listed(t) && !files.contains(t)) { files.push(test); }
        }
        if files.is_empty() { return self.command(Command::Notice(format!("{}: no changed tests, or tests of changed Ruby files", id.label()))); }
        // One framework per run: the more common one; the others are named.
        let (spec, unit): (Vec<String>, Vec<String>) = files.into_iter().partition(|f| f.ends_with("_spec.rb"));
        let (chosen, framework, left) = if spec.len() >= unit.len() { (spec, Framework::RSpec, unit) } else { (unit, Framework::Minitest, spec) };
        let targets = chosen.iter().map(|rel| Target { file: root.join(rel), line: None, framework, selector: None, lines: Vec::new() }).collect();
        let effect = self.start_tests(targets, None);
        if !left.is_empty() { self.state.messages.push(format!("{} not run with them ({}); run them separately", left.len(), if framework == Framework::RSpec { "Minitest" } else { "RSpec" })); }
        effect
    }

    /// The Changed watcher saw `paths` change: results of tests in them become stale.
    pub(super) fn tests_changed(&mut self, paths: &std::collections::BTreeSet<PathBuf>, overflow: bool) {
        let files: Vec<PathBuf> = self.state.test_results.files().filter(|f| overflow || paths.contains(*f)).map(Path::to_path_buf).collect();
        for file in files { self.state.test_results.changed(&file); }
    }
}

/// Files changed in the worktree at `root` (against HEAD, untracked included), and with `branch` also what the branch
/// changed since it split from its base; relative to `root`.
fn changed_files(root: &Path, branch: bool) -> Result<Vec<String>, String> {
    let git = |args: &[&str]| -> Result<String, String> {
        lenz_content::git::run(root, args).map(|out| String::from_utf8_lossy(&out).into_owned())
    };
    let mut files: Vec<String> = Vec::new();
    let mut add = |text: String| for line in text.lines().filter(|l| !l.is_empty()) { if !files.iter().any(|f| f == line) { files.push(line.to_owned()); } };
    add(git(&["diff", "--name-only", "--relative", "HEAD"])?);
    add(git(&["ls-files", "--others", "--exclude-standard"])?);
    if branch {
        let base = lenz_content::branches::default_base(root).ok_or("No base branch found")?;
        let fork = lenz_content::branches::merge_base(root, &base.name, "HEAD")?;
        add(git(&["diff", "--name-only", "--relative", &fork, "HEAD"])?);
    }
    Ok(files)
}

fn with_newline(text: &str) -> String {
    if text.ends_with('\n') { text.to_owned() } else { format!("{text}\n") }
}

fn results_root(state: &State) -> Option<PathBuf> {
    state.project.as_ref().map(|p| p.root().to_path_buf())
}

fn results_path(root: Option<PathBuf>, path: &Path) -> Arc<str> {
    root.as_deref().and_then(|r| path.strip_prefix(r).ok()).unwrap_or(path).to_string_lossy().into_owned().into()
}

/// The runner of the tests in `tests` (file `rel`).
fn framework_of(tests: &TabTests, rel: &str) -> Framework {
    let style = tests.get(0).map_or(lenz_content::highlight::TestStyle::Spec, |t| t.item.style);
    Framework::of(style, rel)
}

fn target_of(file: &Path, rel: &str, tests: &TabTests, test: &Test<'_>) -> Target {
    let framework = Framework::of(test.item.style, rel);
    let mut lines = Vec::new();
    if test.is_group() {
        // The tests it holds; a group holding every test in the file runs the file itself.
        let leaves: Vec<Test<'_>> = tests.iter().filter(|t| !t.is_group()).collect();
        let held: Vec<u32> = leaves.iter().filter(|t| tests.holds(test.index, t)).map(|t| t.first_line as u32 + 1).collect();
        if !held.is_empty() && held.len() == leaves.len() && !tests.limited() {
            return Target { file: file.to_path_buf(), line: None, framework, selector: None, lines: Vec::new() };
        }
        lines = held;
    }
    let selector = (framework == Framework::Minitest).then(|| selector_of(tests, test)).flatten();
    Target { file: file.to_path_buf(), line: Some(test.first_line as u32 + 1), framework, selector, lines }
}

/// What plain Minitest filters `test` by.
fn selector_of(tests: &TabTests, test: &Test<'_>) -> Option<Selector> {
    use lenz_content::highlight::TestStyle;
    let parent = test.item.parent.and_then(|p| tests.get(p as usize));
    match (test.item.style, test.is_group()) {
        (TestStyle::Unit, false) => test.item.method.clone().map(Selector::Method),
        (TestStyle::Unit, true) => Some(Selector::Class(test.item.name.clone())),
        (TestStyle::Spec, false) => {
            let own = parent.map_or(test.item.name.as_str(), |p| test.item.name.strip_prefix(p.item.name.as_str()).unwrap_or(&test.item.name).trim_start());
            Some(Selector::Example(own.to_owned()))
        }
        (TestStyle::Spec, true) => {
            // Nested `describe`s name nested classes: `Calc::Adding`.
            let mut names = vec![];
            let mut at = Some(*test);
            while let Some(t) = at {
                let up = t.item.parent.and_then(|p| tests.get(p as usize));
                names.push(up.map_or(t.item.name.as_str(), |p| t.item.name.strip_prefix(p.item.name.as_str()).unwrap_or(&t.item.name).trim_start()).to_owned());
                at = up;
            }
            names.reverse();
            Some(Selector::Class(names.join("::")))
        }
    }
}
