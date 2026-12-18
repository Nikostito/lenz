//! Run Configurations and the debugger in the session.
//!
//! Run starts a configuration ([`crate::run_config`]) in the Run terminal tab. Debug starts it under Ruby's debug gem
//! listening on a private socket, and connects to that socket off the UI thread; from then on every message the
//! adapter sends re-enters as [`Completion::Debug`] and feeds the session's [`Debugger`], whose requests go back
//! out at once. Debug Test at Caret runs the test runner's own command the same way, so its results still arrive.
//!
//! Nothing here runs or allocates before the first Run or Debug: the session holds empty state until then.
//!
//! What a frontend shows: the debugger's state ([`State::debug`]), its view in the results panel
//! ([`ResultsKind::Debug`]: frames, variables, watches and the console as rows), and per-line marks in the gutter
//! ([`State::debug_marks`]). A stop opens its frame's file at its line.

use super::*;
use crate::run_config::{self, Configuration};
use debug_core::{Connection, Debugger, Incoming, Step};
use std::sync::atomic::AtomicBool;

/// The terminal tab Run and Debug reuse.
const REUSE: &str = "lenz-run";
/// How long Debug waits for the debug gem's socket: `bundle exec` and the gem load before it opens.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// Console rows shown in the debug view, newest last.
const CONSOLE_ROWS: usize = 400;
/// Lines above the execution point that show the values they name.
pub const INLINE_LINES: usize = 40;
/// The characters of one value shown inline.
const INLINE_VALUE_CHARS: usize = 40;

/// A debugger command from a menu, a key or the debug view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DebugCommand {
    Resume,
    Pause,
    Step(Step),
    /// Evaluate in the selected frame; the answer goes to the console.
    Evaluate(String),
    AddWatch(String),
    RemoveWatch(usize),
    /// Show frame `n`'s variables and open its line.
    SelectFrame(usize),
    /// Open or close a variable (its key from [`debug_core::VariableRow::key`]).
    Toggle(Vec<String>),
    MoreFrames,
    /// Continue to the active file's caret line (a breakpoint there until the next stop).
    RunToCursor,
    /// Show the debug view in the results panel.
    Show,
}

/// A debug session as the frontends read it: the configuration's name and the debugger's state. It stays after the
/// program ends, until the next Debug, so its console can still be read.
pub struct DebugSession {
    pub label: String,
    id: u64,
    pub debugger: Debugger,
}

/// A breakpoint or the execution point in the gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugMark {
    Breakpoint {
        /// `None` until a debugger answered; `Some(false)` while its file is not loaded (or it could not be set).
        verified: Option<bool>,
        /// It has a condition or is a logpoint.
        conditional: bool,
        enabled: bool,
    },
    /// Where the program stopped (the selected frame's line), on a breakpoint or not.
    Execution { on_breakpoint: bool },
}

impl DebugMark {
    /// One character for the mark, the same in both adapters.
    pub fn glyph(self) -> char {
        match self {
            Self::Breakpoint { enabled: false, .. } => '○',
            Self::Breakpoint { conditional: true, .. } => '◆',
            Self::Breakpoint { .. } => '●',
            Self::Execution { .. } => '➤',
        }
    }

    /// Its colour in palette `p`: the error red for a breakpoint (dimmed while not verified or disabled), the accent
    /// for the execution point.
    pub fn color(self, p: &lenz_content::theme::Palette) -> u32 {
        match self {
            Self::Breakpoint { enabled: false, .. } | Self::Breakpoint { verified: Some(false), .. } => lenz_content::theme::mix(p.error, p.gutter_bg, 0.5),
            Self::Breakpoint { .. } => p.error,
            Self::Execution { .. } => p.accent,
        }
    }
}

/// What the debug view's row `i` stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DebugRow {
    Heading,
    Frame(usize),
    MoreFrames,
    Variable(Vec<String>),
    Watch(usize),
    /// A run of library frames folded into one row (or the row that folds them again).
    LibraryFrames,
    /// The breakpoint at this index of [`crate::breakpoints::Breakpoints::all`].
    Breakpoint(usize),
    Console,
}

/// The program Run or Debug started.
struct Active {
    id: u64,
    /// The program's terminal tab; none for a program Lenz attached to.
    terminal: Option<crate::terminal::Id>,
    generation: u64,
    label: String,
    /// A test run's: its own wake handling reports the end.
    tests: bool,
}

/// The connection of the current debug session.
struct Link {
    id: u64,
    connection: Option<Arc<Connection>>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct Launches {
    next: u64,
    /// What Rerun starts again: the configuration and whether it was debugged.
    last: Option<(Configuration, bool)>,
    active: Option<Active>,
    link: Option<Link>,
    dir: Option<test_runs::PrivateDir>,
    /// The stop the editor last went to, so later messages of the same stop do not move it again.
    shown_stop: Option<(PathBuf, u32, u64)>,
    stops: u64,
    /// Expressions evaluated or watched, newest first: Evaluate's and Add Watch's earlier rows.
    history: Vec<String>,
    /// The project's breakpoints file, once read; saves go there.
    pub(super) file: Option<PathBuf>,
    /// The debug view shows frames outside the project too.
    show_library: bool,
    /// Run to Cursor's place (file, 0-based line): sent with the file's breakpoints until the next stop.
    run_to: Option<(PathBuf, usize)>,
    /// Evaluations whose answers the status bar says, oldest first.
    evaluating: std::collections::VecDeque<String>,
    saves: Arc<std::sync::Mutex<u64>>,
    save_seq: u64,
}

impl Drop for Launches {
    fn drop(&mut self) {
        if let Some(link) = &self.link { link.cancel.store(true, Ordering::Relaxed) }
    }
}

impl State {
    /// The current (or last) debug session.
    pub fn debug(&self) -> Option<&DebugSession> {
        self.debug.as_deref()
    }

    pub fn breakpoints(&self) -> &crate::breakpoints::Breakpoints {
        &self.breakpoints
    }

    fn execution_point(&self) -> Option<(&Path, usize)> {
        let d = self.debug.as_ref()?;
        if *d.debugger.status() != debug_core::Status::Stopped { return None }
        let f = d.debugger.selected_frame()?;
        Some((f.path.as_deref()?, (f.line as usize).checked_sub(1)?))
    }

    /// Whether `tab`'s gutter has the breakpoint column: Ruby files, and any file with a breakpoint or the execution
    /// point. Lenz SQL's host has none.
    pub fn has_debug_column(&self, tab: TabId) -> bool {
        if self.host.is_some() { return false }
        let Some(t) = self.tabs.iter().find(|t| t.id == tab) else { return false };
        if t.untitled() { return false }
        let ruby = t.source.extension().is_some_and(|e| e == "rb" || e == "rake" || e == "ru") || t.source.file_name().is_some_and(|n| n == "Rakefile" || n == "Gemfile");
        ruby || self.breakpoints.has(&t.source) || self.execution_point().is_some_and(|(p, _)| p == t.source)
    }

    /// The marks on lines `rows` of `tab`, by line: its breakpoints, and the execution point over the breakpoint
    /// on its line.
    pub fn debug_marks(&self, tab: TabId, rows: std::ops::Range<usize>) -> Vec<(usize, DebugMark)> {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab) else { return Vec::new() };
        let reported = self.debug.as_ref().map(|d| d.debugger.breakpoints(&t.source));
        let mut marks: Vec<(usize, DebugMark)> = self.breakpoints.in_rows(&t.source, rows.clone()).map(|b| {
            let verified = reported.and_then(|r| r.iter().find(|r| r.spec.line == b.line() as u32 + 1)).and_then(|r| r.verified);
            (b.line(), DebugMark::Breakpoint { verified: if b.enabled { verified } else { None }, conditional: b.condition.is_some() || b.log_message.is_some(), enabled: b.enabled })
        }).collect();
        if let Some((path, line)) = self.execution_point().filter(|(p, l)| *p == t.source && rows.contains(l)) {
            let _ = path;
            let on_breakpoint = marks.iter().any(|(l, _)| *l == line);
            marks.retain(|(l, _)| *l != line);
            marks.push((line, DebugMark::Execution { on_breakpoint }));
            marks.sort_by_key(|(l, _)| *l);
        }
        marks
    }

    /// Whether `tab` shows the stopped frame's file, so its lines may carry [`Self::inline_debug_values`].
    pub fn has_inline_debug(&self, tab: TabId) -> bool {
        self.tabs.iter().find(|t| t.id == tab).is_some_and(|t| self.execution_point().is_some_and(|(p, _)| p == t.source))
    }

    /// While stopped, after line `line` of `tab`: the values of the selected frame's locals that line names, as
    /// RubyMine's inline debugger shows them (`count = 1  greeting = "hello 1"`), on the lines from the execution
    /// point up to [`INLINE_LINES`] above it.
    pub fn inline_debug_values(&self, tab: TabId, line: usize) -> Option<String> {
        // Nothing is stopped (the usual case): one check, no lookup.
        let (path, at) = self.execution_point()?;
        if line > at || at - line > INLINE_LINES { return None }
        let t = self.tabs.iter().find(|t| t.id == tab)?;
        if path != t.source { return None }
        let snapshot = self.view(tab)?.snapshot();
        let text = snapshot.range(snapshot.line_range(line)?)?;
        let ident = |c: char| c.is_alphanumeric() || c == '_';
        let names = |name: &str| text.match_indices(name).any(|(i, _)| {
            let before = text.get(..i).and_then(|s| s.chars().next_back());
            let after = text.get(i + name.len()..).and_then(|s| s.chars().next());
            !before.is_some_and(|c| ident(c) || c == '@' || c == '$' || c == '.') && !after.is_some_and(ident)
        });
        let d = self.debug.as_ref()?;
        let shown: Vec<String> = d.debugger.locals().into_iter()
            .filter(|(name, _)| !name.starts_with('%') && !name.is_empty() && names(name))
            .take(4)
            .map(|(name, value)| {
                let value: String = value.replace('\n', " ").chars().take(INLINE_VALUE_CHARS).collect();
                format!("{name} = {value}")
            })
            .collect();
        (!shown.is_empty()).then(|| shown.join("  "))
    }

    /// What the mark on `line` of `tab` is, for a tooltip or the status line.
    pub fn debug_mark_tooltip(&self, tab: TabId, line: usize) -> Option<String> {
        let (_, mark) = self.debug_marks(tab, line..line + 1).into_iter().next()?;
        let t = self.tabs.iter().find(|t| t.id == tab)?;
        Some(match mark {
            DebugMark::Execution { .. } => {
                let d = self.debug.as_ref()?;
                let stop = d.debugger.stop().map(|s| s.reason.as_str()).unwrap_or("paused");
                format!("Stopped here ({stop}); F9 or Debug › Resume continues")
            }
            DebugMark::Breakpoint { enabled: false, .. } => "Breakpoint (disabled)".into(),
            DebugMark::Breakpoint { verified, .. } => {
                let b = self.breakpoints.at(&t.source, line)?;
                let what = match (&b.condition, &b.log_message) {
                    (_, Some(m)) => format!("Logpoint: {m}"),
                    (Some(c), None) => format!("Breakpoint when {c}"),
                    (None, None) => "Breakpoint".into(),
                };
                let state = match verified {
                    Some(true) => "",
                    Some(false) => " (not set yet: its file is not loaded, or the line has no code)",
                    None => "",
                };
                format!("{what}{state}; click to remove")
            }
        })
    }
}

impl Session {
    pub(super) fn launch_disabled(&self, id: CommandId) -> Option<&'static str> {
        let project = self.state.project.as_ref().map(|p| p.root());
        let debug = self.state.debug.as_ref().map(|d| d.debugger.status());
        let connected = self.launches.link.as_ref().is_some_and(|l| l.connection.is_some());
        let stopped = connected && debug == Some(&debug_core::Status::Stopped);
        let ruby_file = self.state.active().filter(|t| !t.untitled()).is_some_and(|t| t.source.extension().is_some_and(|e| e == "rb"));
        if !cfg!(any(target_os = "linux", target_os = "macos")) && !matches!(id, CommandId::ToggleBreakpoint | CommandId::ClearBreakpoints | CommandId::EditRunConfigurations) {
            return Some("Run and Debug are currently supported on Linux and macOS");
        }
        match id {
            CommandId::RunConfiguration | CommandId::DebugConfiguration => project.is_none().then_some("Open a project folder first"),
            CommandId::EditRunConfigurations => project.is_none().then_some("Open a project folder first"),
            CommandId::RunCurrentFile | CommandId::DebugCurrentFile => match () {
                _ if project.is_none() => Some("Open a project folder first"),
                _ if !ruby_file => Some("The active file is not a saved Ruby file"),
                _ => None,
            },
            CommandId::DebugTestAtCaret => self.test_disabled(CommandId::RunTestAtCaret),
            CommandId::Relaunch => self.launches.last.is_none().then_some("Nothing was run yet"),
            CommandId::StopLaunch => self.launches.active.is_none().then_some("Nothing is running"),
            CommandId::ToggleBreakpoint => match self.state.active() {
                None => Some("No file is open"),
                Some(t) if t.untitled() => Some(UNTITLED_NO_FILE),
                Some(_) => None,
            },
            CommandId::ClearBreakpoints => self.state.breakpoints.is_empty().then_some("There are no breakpoints"),
            CommandId::Resume | CommandId::StepOver | CommandId::StepInto | CommandId::StepOut | CommandId::RunToCursor => (!stopped).then_some("The program is not stopped in the debugger"),
            CommandId::Pause => (!(connected && debug == Some(&debug_core::Status::Running))).then_some("Nothing is running in the debugger"),
            CommandId::EvaluateExpression | CommandId::AddWatch => (!connected || debug == Some(&debug_core::Status::Ended)).then_some("No debug session is running"),
            CommandId::ShowDebugger => (self.state.debug.is_none() && self.state.breakpoints.is_empty()).then_some("Nothing was debugged yet and there are no breakpoints"),
            CommandId::StopOnExceptions => None,
            CommandId::RemoveWatch => self.selected_watch().is_none().then_some("Select a watch in the debug view"),
            CommandId::EditBreakpointCondition | CommandId::SetLogpoint => self.launch_disabled(CommandId::ToggleBreakpoint),
            CommandId::ToggleBreakpointEnabled => match self.caret_breakpoint() {
                None => Some("There is no breakpoint on the caret's line"),
                Some(_) => None,
            },
            _ => None,
        }
    }

    /// What the breakpoint or execution point on the caret's line is (the terminal's status line says it there).
    pub fn caret_debug_tooltip(&self) -> Option<String> {
        let tab = self.state.active()?;
        self.state.debug_mark_tooltip(tab.id, self.caret_line(tab)?)
    }

    /// The configurations Run… and Debug… list: the project's, then the active Ruby file as a script.
    pub(crate) fn run_configurations(&self) -> Vec<Configuration> {
        let Some(root) = self.state.project.as_ref().map(|p| p.root().to_path_buf()) else { return Vec::new() };
        let (mut list, _) = run_config::all(&root);
        if let Some(t) = self.state.active().filter(|t| !t.untitled() && t.source.extension().is_some_and(|e| e == "rb") && t.source.starts_with(&root)) {
            list.push(run_config::current_file(&root, &t.source));
        }
        list
    }

    fn launch_refused(&mut self, why: &str) -> Effect {
        self.state.messages.push(why.to_owned());
        Effect { repaint: true, ..Effect::default() }
    }

    /// Start the configuration named `name` (see [`Self::run_configurations`]), under the debugger when `debug`.
    pub(super) fn launch_named(&mut self, name: &str, debug: bool) -> Effect {
        let found = self.run_configurations().into_iter().find(|c| c.name == name);
        match found {
            Some(c) => self.launch(c, debug),
            None => {
                let root = self.state.project.as_ref().map(|p| p.root().to_path_buf());
                let error = root.and_then(|r| run_config::all(&r).1);
                self.launch_refused(&error.unwrap_or_else(|| format!("There is no configuration named “{name}”")))
            }
        }
    }

    pub(super) fn launch_file(&mut self, debug: bool) -> Effect {
        if let Some(why) = self.launch_disabled(if debug { CommandId::DebugCurrentFile } else { CommandId::RunCurrentFile }) { return self.launch_refused(why) }
        let (Some(root), Some(t)) = (self.state.project.as_ref().map(|p| p.root().to_path_buf()), self.state.active()) else { return Effect::default() };
        let c = run_config::current_file(&root, &t.source);
        self.launch(c, debug)
    }

    pub(super) fn relaunch(&mut self) -> Effect {
        match self.launches.last.clone() {
            Some((c, debug)) => self.launch(c, debug),
            None => self.launch_refused("Nothing was run yet"),
        }
    }

    fn socket_path(&mut self, id: u64) -> Result<PathBuf, String> {
        if self.launches.dir.is_none() {
            self.launches.dir = Some(test_runs::PrivateDir::new().map_err(|e| format!("Debug needs a private folder for its socket: {e}"))?);
        }
        let dir = self.launches.dir.as_ref().map(|d| d.0.clone()).unwrap_or_default();
        let path = dir.join(format!("debug-{id}.sock"));
        let _ = std::fs::remove_file(&path);
        Ok(path)
    }

    fn launch(&mut self, c: Configuration, debug: bool) -> Effect {
        if let Some(why) = self.launch_disabled(if debug { CommandId::DebugConfiguration } else { CommandId::RunConfiguration }) { return self.launch_refused(why) }
        if let Some(a) = &self.launches.active {
            return self.launch_refused(&format!("{} is still running; stop it first", a.label));
        }
        let Some(root) = self.state.project.as_ref().map(|p| p.root().to_path_buf()) else { return self.launch_refused("Open a project folder first") };
        let ruby = semantics::provider::ruby_provider_env(self.state.semantics.settings());
        let mut plan = match run_config::plan(&c, &root, &ruby) {
            Ok(p) => p,
            Err(why) => return self.launch_refused(&why),
        };
        self.launches.next += 1;
        let id = self.launches.next;
        let socket = if debug {
            let socket = match self.socket_path(id) { Ok(s) => s, Err(why) => return self.launch_refused(&why) };
            plan = match run_config::debug(plan, &root, &socket) { Ok(p) => p, Err(why) => return self.launch_refused(&why) };
            Some(socket)
        } else { None };
        let label = plan.label.clone();
        let program = crate::terminal::Program { program: plan.program, args: plan.args, env: plan.env, cwd: plan.cwd, label: label.clone() };
        // The program shows in the terminal panel; the keys stay where they were, as for test runs.
        let editing = !self.state.terminal.focused();
        let (terminal, mut effect) = match self.run_in_terminal(program, REUSE) {
            Ok(started) => started,
            Err(why) => return self.launch_refused(&why),
        };
        if editing { self.terminal_command(crate::terminal::Command::Focus(false)); }
        let generation = self.state.terminal.tabs.iter().find(|t| t.id == terminal).map_or(0, |t| t.generation());
        self.launches.active = Some(Active { id, terminal: Some(terminal), generation, label: label.clone(), tests: false });
        let verb = if debug { "Debugging" } else { "Running" };
        self.state.messages.push(match &plan.ruby {
            Some(ruby) => format!("{verb} {} (Ruby from providers.ruby-lsp: {})", c.name, ruby.display()),
            None => format!("{verb} {}", c.name),
        });
        self.launches.last = Some((c, debug));
        if let Some(socket) = socket { self.start_debugger(id, label, socket) }
        effect.repaint = true;
        effect
    }

    /// Start a debug session for the program just started with `socket`: the debugger state, its breakpoints, the
    /// debug view, and the connection off the UI thread.
    fn start_debugger(&mut self, id: u64, label: String, socket: PathBuf) {
        self.start_debugger_with(Debugger::new(), id, label, socket)
    }

    fn start_debugger_with(&mut self, mut debugger: Debugger, id: u64, label: String, socket: PathBuf) {
        for source in self.state.breakpoints.sources() {
            debugger.set_breakpoints(&source, self.state.breakpoints.specs(&source));
        }
        if self.state.settings.debug_exceptions { debugger.set_exception_filters(vec!["any".into()]) }
        debugger.note(&format!("Waiting for the debugger of {label}…"));
        self.state.debug = Some(Box::new(DebugSession { label, id, debugger }));
        self.launches.shown_stop = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.launches.link = Some(Link { id, connection: None, cancel: cancel.clone() });
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new().name("debug-connect".into()).spawn(move || {
            let deliver = { let tx = tx.clone(); move |m: Incoming| { let _ = tx.send_blocking(Completion::Debug { id, message: m }); } };
            let result = Connection::connect(&socket, CONNECT_TIMEOUT, &cancel, deliver).map(Arc::new).map_err(|e| e.to_string());
            let _ = tx.send_blocking(Completion::DebugConnected { id, result });
        });
        if let Err(e) = spawned {
            self.debug_ended_with(&format!("The debugger could not start: {e}"));
        }
        self.show_debug_view();
    }

    /// Attach to Debugger: a debug session for the program serving the debug gem on `socket`, which keeps running.
    pub(super) fn attach_debugger(&mut self, socket: PathBuf) -> Effect {
        if let Some(why) = self.launch_disabled(CommandId::AttachToDebugger) { return self.launch_refused(why) }
        if let Some(a) = &self.launches.active {
            return self.launch_refused(&format!("{} is still running; stop it first", a.label));
        }
        let pid = socket.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("rdbg-")).unwrap_or("?").to_owned();
        let label = format!("Ruby {pid}");
        self.launches.next += 1;
        let id = self.launches.next;
        self.launches.active = Some(Active { id, terminal: None, generation: 0, label: label.clone(), tests: false });
        self.state.messages.push(format!("Attaching to {label}"));
        self.start_debugger_with(Debugger::attach(), id, label, socket);
        Effect { repaint: true, ..Effect::default() }
    }

    /// Debug Test at Caret: the test runner's own command under the debug gem.
    pub(super) fn debug_tests(&mut self, scope: RunScope) -> Effect {
        if let Some(a) = &self.launches.active {
            return self.launch_refused(&format!("{} is still running; stop it first", a.label));
        }
        self.test_runs.debug_next = true;
        let effect = self.run_tests(scope);
        self.test_runs.debug_next = false;
        effect
    }

    /// For the test runner: put `plan` under the debug gem and start its debug session once the run started.
    pub(super) fn debug_test_plan(&mut self, plan: crate::test_run::Plan, root: &Path) -> Result<(crate::test_run::Plan, u64, PathBuf), String> {
        self.launches.next += 1;
        let id = self.launches.next;
        let socket = self.socket_path(id)?;
        let plan = run_config::debug(plan, root, &socket)?;
        Ok((plan, id, socket))
    }

    pub(super) fn debug_test_started(&mut self, id: u64, terminal: crate::terminal::Id, generation: u64, label: String, socket: PathBuf) {
        self.launches.active = Some(Active { id, terminal: Some(terminal), generation, label: label.clone(), tests: true });
        self.start_debugger(id, label, socket);
    }

    /// Stop what Run or Debug started: a debugged program is told to end through the debugger (no question
    /// asked); anything else is stopped as its terminal tab's Stop does (which asks).
    pub(super) fn stop_launch(&mut self) -> Effect {
        let Some(a) = &self.launches.active else { return self.launch_refused("Nothing is running") };
        let terminal = a.terminal;
        let connected = self.launches.link.as_ref().and_then(|l| l.connection.clone());
        let running = self.state.debug.as_ref().is_some_and(|d| *d.debugger.status() != debug_core::Status::Ended);
        if let (Some(_), true) = (connected, running) {
            // A program Lenz attached to goes on: Stop detaches from it.
            if let Some(d) = self.state.debug.as_mut() {
                let attached = d.debugger.attached();
                d.debugger.disconnect(!attached);
                d.debugger.note(if attached { "Detaching…" } else { "Stopping the program…" });
            }
            self.flush_debugger();
            return Effect { repaint: true, ..Effect::default() };
        }
        if let Some(link) = &self.launches.link { link.cancel.store(true, Ordering::Relaxed) }
        let Some(terminal) = terminal else {
            self.launches.active = None;
            return Effect { repaint: true, ..Effect::default() };
        };
        self.terminal_command(crate::terminal::Command::Activate(terminal));
        self.terminal_command(crate::terminal::Command::Stop)
    }

    /// Send what the debugger asked for.
    fn flush_debugger(&mut self) {
        let Some(d) = self.state.debug.as_mut() else { return };
        let out = d.debugger.take_outbox();
        let Some(c) = self.launches.link.as_ref().filter(|l| l.id == d.id).and_then(|l| l.connection.clone()) else { return };
        for m in out {
            if c.send(&m).is_err() { break }
        }
    }

    fn debug_ended_with(&mut self, why: &str) {
        if let Some(d) = self.state.debug.as_mut() {
            d.debugger.note(why);
            d.debugger.closed();
        }
        self.state.messages.push(why.to_owned());
    }

    pub(super) fn debug_connected(&mut self, id: u64, result: Result<Arc<Connection>, String>) -> Effect {
        let current = self.launches.link.as_ref().is_some_and(|l| l.id == id) && self.state.debug.as_ref().is_some_and(|d| d.id == id);
        if !current { return Effect::default() }
        match result {
            Ok(c) => {
                if let Some(l) = self.launches.link.as_mut() { l.connection = Some(c) }
                if let Some(d) = self.state.debug.as_mut() { d.debugger.note("Connected") }
                self.flush_debugger();
            }
            Err(e) => {
                let ended = self.launches.active.as_ref().is_none_or(|a| a.id != id);
                if !ended { self.debug_ended_with(&format!("The debugger did not connect: {e}")) }
            }
        }
        self.refresh_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }

    pub(super) fn debug_message(&mut self, id: u64, message: Incoming) -> Effect {
        let Some(d) = self.state.debug.as_mut().filter(|d| d.id == id) else { return Effect::default() };
        let before = d.debugger.revision();
        let said = d.debugger.console_count();
        match message {
            Incoming::Message(m) => d.debugger.handle(&m),
            Incoming::Closed { .. } => d.debugger.closed(),
        }
        let changed = d.debugger.revision() != before;
        // Run to Cursor's breakpoint lasts until the program stops again (there or elsewhere) or ends.
        if matches!(d.debugger.status(), debug_core::Status::Stopped | debug_core::Status::Ended) && let Some((source, _)) = self.launches.run_to.take()
            && *d.debugger.status() == debug_core::Status::Stopped {
            d.debugger.set_breakpoints(&source, self.state.breakpoints.specs(&source));
        }
        // An evaluation's answer is said in the status bar too: the console may be out of view.
        let new = (d.debugger.console_count() - said).min(d.debugger.console().len() as u64) as usize;
        let answers: Vec<debug_core::ConsoleLine> = d.debugger.console().rev().take(new).rev()
            .filter(|l| matches!(l.kind, debug_core::ConsoleKind::Result | debug_core::ConsoleKind::Error)).cloned().collect();
        for a in answers {
            let Some(expression) = self.launches.evaluating.pop_front() else { break };
            let first = a.text.lines().next().unwrap_or_default();
            let shown: String = first.chars().take(200).collect();
            self.state.messages.push(match a.kind {
                debug_core::ConsoleKind::Error => format!("{expression}: {shown}"),
                _ => format!("{expression} = {shown}"),
            });
        }
        self.flush_debugger();
        // A program Lenz attached to has no terminal tab to say it ended: the session's end ends the attachment.
        if self.state.debug.as_ref().is_some_and(|d| d.id == id && *d.debugger.status() == debug_core::Status::Ended)
            && let Some(a) = self.launches.active.take_if(|a| a.id == id && a.terminal.is_none()) {
            self.state.messages.push(format!("Detached from {}", a.label));
        }
        if !changed { return Effect::default() }
        self.follow_stop();
        self.refresh_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }

    /// After a stop, once its top frame is known: open its file at its line, and bring the debug view back.
    fn follow_stop(&mut self) {
        let Some(d) = self.state.debug.as_ref() else { return };
        if *d.debugger.status() != debug_core::Status::Stopped { self.launches.shown_stop = None; return }
        let Some(f) = d.debugger.selected_frame().cloned() else { return };
        let Some(path) = f.path.clone() else { return };
        let key = (path.clone(), f.line, self.launches.stops);
        if self.launches.shown_stop.as_ref().is_some_and(|(p, l, _)| *p == key.0 && *l == key.1) { return }
        let first = self.launches.shown_stop.is_none();
        self.launches.shown_stop = Some(key);
        if first {
            self.launches.stops += 1;
            self.show_debug_view();
            // As in other debuggers, a stop brings the keys to the stopped line, out of a focused terminal.
            if self.state.terminal.focused() { self.terminal_command(crate::terminal::Command::Focus(false)); }
        }
        if path.is_file() {
            let _ = self.command(Command::OpenAt { path, at: lenz_content::goto::LineColumn { line: f.line.max(1), column: None } });
        }
    }

    /// The program of the active run changed in its terminal tab: when it ended, the run is over.
    pub(super) fn launch_wake(&mut self, terminal: crate::terminal::Id) -> Effect {
        let Some(a) = self.launches.active.as_ref().filter(|a| a.terminal == Some(terminal)) else { return Effect::default() };
        let tab = self.state.terminal.tabs.iter().find(|t| t.id == terminal);
        let over = match tab {
            None => true,
            Some(t) if t.generation() != a.generation => true,
            Some(t) => t.exit().is_some() || (!t.running() && !t.starting() && t.error().is_some()),
        };
        if !over { return Effect::default() }
        let exit = tab.and_then(|t| t.exit());
        let Some(a) = self.launches.active.take() else { return Effect::default() };
        if let Some(link) = self.launches.link.as_ref().filter(|l| l.id == a.id) { link.cancel.store(true, Ordering::Relaxed) }
        if let Some(d) = self.state.debug.as_mut().filter(|d| d.id == a.id) {
            if *d.debugger.status() != debug_core::Status::Ended {
                d.debugger.closed();
            }
            d.debugger.note(&match exit { Some(e) => format!("{} ended: {e}", a.label), None => format!("{} ended", a.label) });
        }
        if !a.tests {
            self.state.messages.push(match exit { Some(e) => format!("{} ended: {e}", a.label), None => format!("{} ended", a.label) });
        }
        self.refresh_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }

    /// The active file and caret line, when the active tab is a file.
    fn caret_place(&self) -> Option<(PathBuf, usize)> {
        let tab = self.state.active().filter(|t| !t.untitled())?;
        Some((tab.source.clone(), self.caret_line(tab)?))
    }

    fn caret_breakpoint(&self) -> Option<&crate::breakpoints::Breakpoint> {
        let (source, line) = self.caret_place()?;
        self.state.breakpoints.at(&source, line)
    }

    /// The caret line's breakpoint condition (or logpoint message), for its chooser's current row.
    pub(super) fn caret_breakpoint_texts(&self, log: bool) -> Vec<(String, String)> {
        let b = self.caret_breakpoint();
        let text = b.and_then(|b| if log { b.log_message.clone() } else { b.condition.clone() });
        text.into_iter().map(|t| (t, String::new())).collect()
    }

    /// Change the caret line's breakpoint (added there first when there is none).
    pub(super) fn edit_caret_breakpoint(&mut self, change: impl FnOnce(&mut crate::breakpoints::Breakpoint)) -> Effect {
        let Some((source, line)) = self.caret_place() else { return self.launch_refused("No file is open") };
        if self.state.breakpoints.at(&source, line).is_none() {
            let Some(doc) = self.state.active().and_then(|t| self.state.source(t.id)).cloned() else { return Effect::default() };
            self.state.breakpoints.toggle(&source, &doc, line);
        }
        self.state.breakpoints.update(&source, line, change);
        self.breakpoints_changed(&[source]);
        self.save_breakpoints();
        Effect { repaint: true, ..Effect::default() }
    }

    /// The watch selected in the debug view.
    pub(crate) fn selected_watch(&self) -> Option<usize> {
        let r = self.state.results.as_ref().filter(|r| r.kind == ResultsKind::Debug)?;
        match r.debug_rows.get(r.selected?)? { DebugRow::Watch(i) => Some(*i), _ => None }
    }

    /// Expressions evaluated or watched, newest first.
    pub(super) fn evaluated(&self) -> &[String] {
        &self.launches.history
    }

    pub(super) fn debug_command(&mut self, c: DebugCommand) -> Effect {
        if c == DebugCommand::Show { return self.show_debug_view() }
        if let DebugCommand::Evaluate(e) | DebugCommand::AddWatch(e) = &c {
            let e = e.trim().to_owned();
            let h = &mut self.launches.history;
            h.retain(|x| *x != e);
            if !e.is_empty() { h.insert(0, e) }
            h.truncate(crate::navigation::LIMIT);
        }
        let Some(d) = self.state.debug.as_mut() else { return self.launch_refused("Nothing was debugged yet") };
        let done = match c {
            DebugCommand::Resume => d.debugger.resume(),
            DebugCommand::Pause => d.debugger.pause(),
            DebugCommand::Step(s) => d.debugger.step(s),
            DebugCommand::Evaluate(e) => {
                d.debugger.evaluate(&e);
                if !e.trim().is_empty() { self.launches.evaluating.push_back(e.trim().to_owned()) }
                true
            }
            DebugCommand::AddWatch(e) => { d.debugger.add_watch(&e); true }
            DebugCommand::RemoveWatch(i) => { d.debugger.remove_watch(i); true }
            DebugCommand::SelectFrame(i) => {
                let moved = d.debugger.select_frame(i);
                if let Some(f) = d.debugger.frames().get(i).cloned() && let Some(path) = f.path.filter(|p| p.is_file()) {
                    self.flush_debugger();
                    let _ = self.command(Command::OpenAt { path, at: lenz_content::goto::LineColumn { line: f.line.max(1), column: None } });
                    self.refresh_debug_view();
                    return Effect { repaint: true, ..Effect::default() };
                }
                moved
            }
            DebugCommand::Toggle(key) => { d.debugger.toggle(&key); true }
            DebugCommand::MoreFrames => { d.debugger.load_more_frames(); true }
            DebugCommand::RunToCursor => {
                let Some((source, line)) = self.caret_place() else { return self.launch_refused("No file is open") };
                let mut specs = self.state.breakpoints.specs(&source);
                if !specs.iter().any(|s| s.line as usize == line + 1) { specs.push(debug_core::Spec { line: line as u32 + 1, ..Default::default() }) }
                let Some(d) = self.state.debug.as_mut() else { return Effect::default() };
                d.debugger.set_breakpoints(&source, specs);
                let resumed = d.debugger.resume();
                if resumed { self.launches.run_to = Some((source, line)) }
                resumed
            }
            DebugCommand::Show => true,
        };
        if !done { return self.launch_refused("The program is not stopped in the debugger") }
        self.flush_debugger();
        self.refresh_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }

    /// Toggle the breakpoint on `line` of the active file (the caret's line when `None`).
    /// The project's saved breakpoints were read: they replace another project's, keeping any set meanwhile.
    pub(super) fn breakpoints_read(&mut self, file: PathBuf, result: Result<crate::breakpoints::Breakpoints, String>) -> Effect {
        let root = self.state.project.as_ref().map(|p| p.root().to_path_buf());
        let mut loaded = match result {
            Ok(b) => b,
            Err(why) => {
                // A file Lenz cannot read is left alone: nothing is saved over it this session.
                self.state.messages.push(format!("Breakpoints were not restored: {why}"));
                self.launches.file = None;
                return Effect { repaint: true, ..Effect::default() };
            }
        };
        self.launches.file = Some(file);
        // Breakpoints set in this project before the file was read stay; another project's go.
        let mut mine = self.state.breakpoints.clone();
        match root.as_deref() { Some(r) => mine.retain_under(r), None => { let _ = mine.clear(); } }
        loaded.merge(mine);
        // Open files' breakpoints go to their lines' text now.
        for (source, doc) in self.state.tabs.iter().filter_map(|t| self.state.source(t.id).map(|s| (t.source.clone(), s.clone()))).collect::<Vec<_>>() {
            loaded.relocate(&source, &doc);
        }
        let sources: Vec<PathBuf> = self.state.breakpoints.sources().into_iter().chain(loaded.sources()).collect();
        self.state.breakpoints = loaded;
        if let Some(d) = self.state.debug.as_mut().filter(|d| *d.debugger.status() != debug_core::Status::Ended) {
            for s in &sources { d.debugger.set_breakpoints(s, self.state.breakpoints.specs(s)) }
        }
        self.flush_debugger();
        self.refresh_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }

    /// Write the project's breakpoints in the background (the newest save wins).
    fn save_breakpoints(&mut self) {
        let (Some(file), Some(root)) = (self.launches.file.clone(), self.state.project.as_ref().map(|p| p.root().to_path_buf())) else { return };
        let bytes = self.state.breakpoints.to_json(&root);
        self.launches.save_seq += 1;
        let (seq, saves) = (self.launches.save_seq, self.launches.saves.clone());
        self.jobs.submit(Priority::Background, move || {
            let mut written = saves.lock().unwrap_or_else(|e| e.into_inner());
            if *written < seq {
                if let Some(dir) = file.parent() { let _ = std::fs::create_dir_all(dir); }
                crate::places::write_atomic(&file, &bytes);
                *written = seq;
            }
        });
    }

    pub(super) fn toggle_breakpoint(&mut self, line: Option<usize>) -> Effect {
        if let Some(why) = self.launch_disabled(CommandId::ToggleBreakpoint) { return self.launch_refused(why) }
        let Some(tab) = self.state.active() else { return Effect::default() };
        let (source, id) = (tab.source.clone(), tab.id);
        let Some(doc) = self.state.source(id).cloned() else { return Effect::default() };
        let line = line.unwrap_or_else(|| self.state.active().and_then(|t| t.selection()).map_or(0, |s| doc.line_of(s.head)));
        self.state.breakpoints.toggle(&source, &doc, line);
        self.breakpoints_changed(&[source]);
        self.save_breakpoints();
        Effect { repaint: true, ..Effect::default() }
    }

    pub(super) fn clear_breakpoints(&mut self) -> Effect {
        let sources = self.state.breakpoints.sources();
        if self.state.breakpoints.clear() { self.breakpoints_changed(&sources); self.save_breakpoints(); }
        Effect { repaint: true, ..Effect::default() }
    }

    /// `sources`' breakpoints changed (toggled, or moved by an edit): a running debugger gets them at once.
    pub(super) fn breakpoints_changed(&mut self, sources: &[PathBuf]) {
        let Some(d) = self.state.debug.as_mut() else { return };
        if *d.debugger.status() == debug_core::Status::Ended { return }
        for s in sources { d.debugger.set_breakpoints(s, self.state.breakpoints.specs(s)) }
        self.flush_debugger();
        self.refresh_debug_view();
    }

    pub(super) fn set_stop_on_exceptions(&mut self, on: bool) -> Effect {
        self.state.settings.debug_exceptions = on;
        self.save_settings();
        if let Some(d) = self.state.debug.as_mut() { d.debugger.set_exception_filters(if on { vec!["any".into()] } else { Vec::new() }) }
        self.flush_debugger();
        Effect { repaint: true, ..Effect::default() }
    }

    /// Open the project's run configuration file, creating it with the detected configurations as examples.
    pub(super) fn edit_run_configurations(&mut self) -> Effect {
        let Some(root) = self.state.project.as_ref().map(|p| p.root().to_path_buf()) else { return self.launch_refused("Open a project folder first") };
        let path = root.join(run_config::FILE);
        if !path.exists() {
            let text = run_config::template(&run_config::detect(&root));
            let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
                std::fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
            });
            if let Err(e) = written { return self.launch_refused(&format!("Could not create {}: {e}", run_config::FILE)) }
        }
        self.command(Command::Open(path))
    }

    /// Show the debug view in the results panel (the list it replaces goes to the panel's history).
    pub(super) fn show_debug_view(&mut self) -> Effect {
        if self.state.debug.is_none() && self.state.breakpoints.is_empty() { return self.launch_refused("Nothing was debugged yet and there are no breakpoints") }
        if self.state.results.as_ref().is_some_and(|r| r.kind == ResultsKind::Debug) {
            if let Some(r) = self.state.results.as_mut() { r.hidden = false }
            self.refresh_debug_view();
            return Effect { repaint: true, ..Effect::default() };
        }
        self.search_seq += 1;
        let root = self.state.project.as_ref().map(|p| (p.root().to_path_buf(), p.generation()));
        let results = self.new_results(self.search_seq, ResultsKind::Debug, String::new(), Scope::Project, root, 0, false);
        self.replace_results(results);
        self.refresh_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }

    /// Rebuild the debug view's rows from the debugger, when the panel shows it.
    pub(super) fn refresh_debug_view(&mut self) {
        let debug = self.state.debug.as_deref();
        let breakpoints = &self.state.breakpoints;
        let show_library = self.launches.show_library;
        let Some(r) = self.state.results.as_mut().filter(|r| r.kind == ResultsKind::Debug) else { return };
        let root = r.root.as_ref().map(|(root, _)| root.clone());
        let shown = |p: &Path| -> Arc<str> { root.as_deref().and_then(|r| p.strip_prefix(r).ok()).unwrap_or(p).to_string_lossy().into_owned().into() };
        let mut hits: Vec<search::Hit> = Vec::new();
        let mut rows: Vec<DebugRow> = Vec::new();
        let mut push = |text: String, path: Arc<str>, line: usize, row: DebugRow| {
            hits.push(search::Hit { path, line, range: 0..0, text: text.into(), decl: None, origin: None });
            rows.push(row);
        };
        let Some(d) = debug else {
            r.provider = Some("no debug session: breakpoints".into());
            breakpoint_rows(breakpoints, &shown, &mut push);
            let selected = r.selected.and_then(|i| r.debug_rows.get(i).cloned());
            r.hits = hits;
            r.debug_rows = rows;
            r.selected = selected.and_then(|s| r.debug_rows.iter().position(|x| *x == s));
            r.preview = None;
            r.done = true;
            r.rebuild_rows();
            return;
        };
        let g = &d.debugger;
        let status = match g.status() {
            debug_core::Status::Starting => "starting".to_owned(),
            debug_core::Status::Running => "running".to_owned(),
            debug_core::Status::Stopped => match g.stop() {
                Some(s) => match &s.description { Some(text) if !text.is_empty() => format!("paused: {text}"), _ => format!("paused ({})", s.reason) },
                None => "paused".to_owned(),
            },
            debug_core::Status::Ended => match g.exit_code() { Some(c) => format!("ended (exit code {c})"), None => "ended".to_owned() },
        };
        r.provider = Some(format!("{}: {status}", d.label));
        if !g.frames().is_empty() {
            push("Variables".into(), Arc::from(""), 0, DebugRow::Heading);
            for v in g.variable_rows() {
                let indent = "  ".repeat(v.depth as usize + 1);
                let fold = match v.fold { debug_core::Fold::Leaf => "  ", debug_core::Fold::Closed => "▸ ", debug_core::Fold::Open => "▾ ", debug_core::Fold::Loading => "… " };
                let text = match (v.value.is_empty(), &v.kind) {
                    (true, _) => format!("{indent}{fold}{}", v.name),
                    (false, Some(k)) => format!("{indent}{fold}{} = {} ({k})", v.name, v.value.replace('\n', " ")),
                    (false, None) => format!("{indent}{fold}{} = {}", v.name, v.value.replace('\n', " ")),
                };
                push(text, Arc::from(""), 0, DebugRow::Variable(v.key));
            }
        }
        if !g.watches().is_empty() {
            push("Watches".into(), Arc::from(""), 0, DebugRow::Heading);
            for (i, w) in g.watches().iter().enumerate() {
                let value = match &w.value { None => "…".to_owned(), Some(Ok(v)) => v.replace('\n', " "), Some(Err(e)) => format!("error: {e}") };
                push(format!("  {} = {value}", w.expression), Arc::from(""), 0, DebugRow::Watch(i));
            }
        }
        if !g.frames().is_empty() {
            push("Frames".into(), Arc::from(""), 0, DebugRow::Heading);
            let thread = g.stop().and_then(|s| g.threads().iter().find(|t| t.id == s.thread)).map(|t| t.name.clone());
            if let Some(thread) = thread { push(format!("  thread {thread}"), Arc::from(""), 0, DebugRow::Heading) }
            // A run of frames outside the project (Rails, gems) folds into one row unless shown, the selected frame
            // and the top frame always showing.
            let mine = |f: &debug_core::Frame| root.as_deref().is_some_and(|r| f.path.as_deref().is_some_and(|p| p.starts_with(r)));
            let frames = g.frames();
            let mut i = 0;
            while i < frames.len() {
                let library = |j: usize| !mine(&frames[j]) && j != 0 && j != g.selected_index();
                if !show_library && library(i) {
                    let start = i;
                    while i < frames.len() && library(i) { i += 1 }
                    let n = i - start;
                    push(format!("  … {n} library frame{} (Enter shows them)", if n == 1 { "" } else { "s" }), Arc::from(""), 0, DebugRow::LibraryFrames);
                    continue;
                }
                let f = &frames[i];
                let marker = if i == g.selected_index() { "➤" } else { " " };
                let path = f.path.as_deref().map(|p| short_path(&shown(p))).unwrap_or_else(|| Arc::from(""));
                push(format!("{marker} {}", f.name), path, (f.line as usize).saturating_sub(1), DebugRow::Frame(i));
                i += 1;
            }
            if show_library && frames.iter().any(|f| !mine(f)) { push("  Hide library frames".into(), Arc::from(""), 0, DebugRow::LibraryFrames) }
            if g.more_frames() > 0 { push(format!("  … {} more frames (Enter loads them)", g.more_frames()), Arc::from(""), 0, DebugRow::MoreFrames) }
        }
        breakpoint_rows(breakpoints, &shown, &mut push);
        push("Console".into(), Arc::from(""), 0, DebugRow::Heading);
        let skip = g.console().len().saturating_sub(CONSOLE_ROWS);
        for l in g.console().skip(skip) {
            let lead = match l.kind {
                debug_core::ConsoleKind::Input => "› ",
                debug_core::ConsoleKind::Result => "  ",
                debug_core::ConsoleKind::Error => "! ",
                debug_core::ConsoleKind::Output => "  ",
                debug_core::ConsoleKind::Info => "· ",
            };
            for (n, line) in l.text.lines().enumerate() {
                push(format!("{}{line}", if n == 0 { lead } else { "  " }), Arc::from(""), 0, DebugRow::Console);
            }
        }
        let selected = r.selected.and_then(|i| r.debug_rows.get(i).cloned());
        r.hits = hits;
        r.debug_rows = rows;
        // The same row stays selected when it is still there (a frame, a variable), else none.
        r.selected = selected.and_then(|s| r.debug_rows.iter().position(|x| *x == s && s != DebugRow::Heading && s != DebugRow::Console));
        r.preview = None;
        r.done = true;
        r.rebuild_rows();
    }

    /// A row of the debug view was selected (`open`: activated): a frame shows its variables (and opens its line),
    /// a variable opens or closes, the last frames row loads the rest.
    pub(super) fn debug_row(&mut self, i: usize, open: bool) -> Effect {
        let Some(row) = self.state.results.as_ref().filter(|r| r.kind == ResultsKind::Debug).and_then(|r| r.debug_rows.get(i).cloned()) else { return Effect::default() };
        if let Some(r) = self.state.results.as_mut() { r.selected = Some(i) }
        match (row, open) {
            (DebugRow::Frame(n), _) => self.debug_command(DebugCommand::SelectFrame(n)),
            (DebugRow::Variable(key), true) => self.debug_command(DebugCommand::Toggle(key)),
            (DebugRow::MoreFrames, true) => self.debug_command(DebugCommand::MoreFrames),
            (DebugRow::LibraryFrames, true) => {
                self.launches.show_library = !self.launches.show_library;
                self.refresh_debug_view();
                Effect { repaint: true, ..Effect::default() }
            }
            (DebugRow::Breakpoint(n), true) => match self.state.breakpoints.all().get(n).map(|b| (b.mark.source.to_path_buf(), b.line())) {
                Some((path, line)) => self.command(Command::OpenAt { path, at: lenz_content::goto::LineColumn { line: line as u32 + 1, column: None } }),
                None => Effect::default(),
            },
            _ => Effect { repaint: true, ..Effect::default() },
        }
    }
}

/// A frame's place, shortened inside a gem (`actionpack-8.1.4.1/lib/…`) and to its last folders past 80 characters.
fn short_path(path: &str) -> Arc<str> {
    let path = path.rsplit_once("/gems/").map_or(path, |(_, rest)| rest);
    if path.chars().count() <= 80 { return path.into() }
    let tail: Vec<&str> = path.rsplit('/').take(3).collect();
    format!("…/{}", tail.into_iter().rev().collect::<Vec<_>>().join("/")).into()
}

/// The debug view's Breakpoints section: each breakpoint at its place, with its condition or message.
fn breakpoint_rows(breakpoints: &crate::breakpoints::Breakpoints, shown: &dyn Fn(&Path) -> Arc<str>, push: &mut dyn FnMut(String, Arc<str>, usize, DebugRow)) {
    if breakpoints.is_empty() { return }
    push("Breakpoints".into(), Arc::from(""), 0, DebugRow::Heading);
    for (i, b) in breakpoints.all().iter().enumerate() {
        let what = match (&b.log_message, &b.condition) {
            (Some(m), _) => format!("logs “{m}”"),
            (None, Some(c)) => format!("when {c}"),
            (None, None) => String::new(),
        };
        let off = if b.enabled { "" } else { " (disabled)" };
        let glyph = DebugMark::Breakpoint { verified: None, conditional: b.condition.is_some() || b.log_message.is_some(), enabled: b.enabled }.glyph();
        push(format!("{glyph} {what}{off}").trim_end().to_owned(), shown(&b.mark.source), b.line(), DebugRow::Breakpoint(i));
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Session {
    /// For adapter tests: a debug session stopped at `line` (1-based) of `path`, its frame `<main>` with the local
    /// `a = 1`, as if Ruby's debug gem had answered; nothing runs and nothing is connected. Its file opens at the line
    /// and the debug view shows, as after a real stop.
    pub fn debug_stop_for_tests(&mut self, path: &Path, line: u32) -> Effect {
        use serde_json::{Value, json};
        let mut d = Debugger::new();
        for source in self.state.breakpoints.sources() { d.set_breakpoints(&source, self.state.breakpoints.specs(&source)) }
        let mut seq = 1000;
        let mut answer = |d: &mut Debugger, r: &Value| {
            seq += 1;
            let body = match r["command"].as_str().unwrap_or_default() {
                "threads" => json!({"threads": [{"id": 1, "name": "#1 main"}]}),
                "stackTrace" => json!({"stackFrames": [{"id": 1, "name": "<main>", "line": line, "source": {"path": path}}], "totalFrames": 1}),
                "scopes" => json!({"scopes": [{"name": "Local variables", "variablesReference": 7}]}),
                "variables" => json!({"variables": [{"name": "a", "value": "1", "type": "Integer", "variablesReference": 0}]}),
                "setBreakpoints" => json!({"breakpoints": r["arguments"]["breakpoints"].as_array().map(|a| a.iter().map(|b| json!({"verified": true, "line": b["line"]})).collect::<Vec<_>>())}),
                _ => Value::Null,
            };
            d.handle(&json!({"seq": seq, "type": "response", "request_seq": r["seq"], "command": r["command"], "success": true, "body": body}));
        };
        let mut drain = |d: &mut Debugger| loop {
            let out = d.take_outbox();
            if out.is_empty() { break }
            for r in out { answer(d, &r) }
        };
        drain(&mut d);
        d.handle(&json!({"seq": 1, "type": "event", "event": "initialized"}));
        drain(&mut d);
        d.handle(&json!({"seq": 2, "type": "event", "event": "stopped", "body": {"reason": "breakpoint", "threadId": 1, "allThreadsStopped": true}}));
        drain(&mut d);
        self.launches.next += 1;
        self.state.debug = Some(Box::new(DebugSession { label: "Debug Test".into(), id: self.launches.next, debugger: d }));
        self.launches.shown_stop = None;
        self.follow_stop();
        self.show_debug_view();
        Effect { repaint: true, ..Effect::default() }
    }
}
