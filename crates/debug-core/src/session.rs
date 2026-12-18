//! A debug session's state, kept from the adapter's messages: whether the program runs, where it stopped, its
//! frames, scopes and variables, the console and watches, and each breakpoint's verification.
//!
//! It does no I/O. Its owner feeds it every message ([`Debugger::handle`]) and sends what [`Debugger::take_outbox`]
//! returns, so the whole protocol is testable without an adapter. What it shows after a stop is fetched lazily:
//! the top frame's scopes, the first scope's variables and the children of nodes the user opened. Answers that
//! belong to an earlier stop are dropped by generation: a `variablesReference` is only valid while stopped.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Console entries kept; older ones are dropped first.
pub const CONSOLE_LIMIT: usize = 2000;
/// The longest value or console text kept in one entry, in bytes (on a character boundary).
pub const TEXT_LIMIT: usize = 4096;
/// Children shown under one node; the rest are counted in a final row.
pub const CHILD_LIMIT: usize = 500;
/// Frames asked for at a stop; more are asked for on request.
pub const FRAME_PAGE: usize = 64;

/// What a breakpoint asks for: a line (1-based), and optionally a condition, a hit count or a log message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub line: u32,
    pub condition: Option<String>,
    pub hit_condition: Option<String>,
    /// A logpoint: print this (with `{expressions}`) instead of stopping.
    pub log_message: Option<String>,
}

/// A breakpoint as the adapter reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    pub spec: Spec,
    pub id: Option<i64>,
    /// `None` before the adapter answered; `Some(false)` while its file is not loaded yet (the debug gem verifies
    /// it with a `breakpoint` event once the file loads) or when it cannot be set.
    pub verified: Option<bool>,
    /// The line the adapter actually placed it on, when different.
    pub line: Option<u32>,
    pub message: Option<String>,
}

/// Whether the program runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Connected; the handshake and configuration are under way.
    Starting,
    Running,
    Stopped,
    /// The session is over: the program exited, the adapter terminated it, or the connection closed.
    Ended,
}

/// Where and why the program stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub thread: i64,
    /// `breakpoint`, `step`, `exception`, `pause`, `entry`…
    pub reason: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<PathBuf>,
    /// 1-based, as the adapter counts (`linesStartAt1`).
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub id: i64,
    pub name: String,
}

/// How a variable row folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Leaf,
    Closed,
    Open,
    Loading,
}

/// One row of the variables tree: a scope at depth 0, its variables below.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableRow {
    pub depth: u16,
    pub name: String,
    pub value: String,
    pub kind: Option<String>,
    pub fold: Fold,
    /// Names from the scope down to this row: what [`Debugger::toggle`] takes, kept across stops.
    pub key: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleKind {
    /// What the user evaluated.
    Input,
    /// Its value.
    Result,
    /// An evaluation's error, or a request the adapter refused.
    Error,
    /// The program's or the adapter's output.
    Output,
    /// What Lenz says about the session.
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsoleLine {
    pub kind: ConsoleKind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watch {
    pub expression: String,
    /// `None` until evaluated at the current stop; `Err` holds the adapter's message.
    pub value: Option<Result<String, String>>,
}

/// A step command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Over,
    Into,
    Out,
}

#[derive(Clone, Debug)]
enum Pending {
    Initialize,
    Launch,
    Breakpoints { path: PathBuf, version: u64 },
    Exceptions,
    ConfigurationDone,
    Threads,
    StackTrace { generation: u64, start: usize },
    Scopes { generation: u64, frame: i64 },
    Variables { generation: u64, reference: i64 },
    Evaluate { generation: u64, purpose: Purpose },
    Control,
    Disconnect,
}

#[derive(Clone, Debug)]
enum Purpose {
    Console,
    Watch(usize),
}

#[derive(Clone, Debug)]
struct Scope {
    name: String,
    reference: i64,
}

#[derive(Clone, Debug)]
struct Variable {
    name: String,
    value: String,
    kind: Option<String>,
    reference: i64,
}

#[derive(Clone, Debug)]
enum Children {
    Loading,
    Loaded(Vec<Variable>),
    Failed(String),
}

struct Breakpoints {
    list: Vec<Breakpoint>,
    /// Bumped on every change, so an answer to an older request is not applied to the newer list.
    version: u64,
}

/// One debug session's state.
pub struct Debugger {
    seq: i64,
    outbox: Vec<Value>,
    pending: HashMap<i64, Pending>,
    status: Status,
    /// The adapter sent `initialized`: breakpoints may be set.
    initialized: bool,
    configured: bool,
    generation: u64,
    breakpoints: BTreeMap<PathBuf, Breakpoints>,
    exception_filters: Vec<String>,
    supported_filters: Vec<(String, String)>,
    threads: Vec<Thread>,
    stop: Option<Stop>,
    frames: Vec<Frame>,
    total_frames: Option<usize>,
    selected: usize,
    scopes: Vec<Scope>,
    nodes: HashMap<i64, Children>,
    expanded: HashSet<Vec<String>>,
    /// Scopes opened by default once; the user's collapsing them is then kept.
    opened_default: bool,
    console: VecDeque<ConsoleLine>,
    watches: Vec<Watch>,
    exit_code: Option<i64>,
    revision: u64,
    /// Console lines ever added (the console keeps the last [`CONSOLE_LIMIT`]).
    said: u64,
    /// The program was already running: `attach` to it (it pauses on connecting, then goes on) instead of `launch`.
    attached: bool,
}

impl Default for Debugger {
    fn default() -> Self {
        Self::new()
    }
}

/// `text` cut to [`TEXT_LIMIT`] bytes on a character boundary, with `…` when cut.
fn bounded(text: &str) -> String {
    if text.len() <= TEXT_LIMIT { return text.to_owned() }
    let mut end = TEXT_LIMIT;
    while !text.is_char_boundary(end) { end -= 1 }
    format!("{}…", text.get(..end).unwrap_or_default())
}

fn string(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

impl Debugger {
    /// A session about to start: its first request (`initialize`) is already in the outbox.
    pub fn new() -> Self {
        let mut d = Self {
            seq: 0, outbox: Vec::new(), pending: HashMap::new(), status: Status::Starting, initialized: false,
            configured: false, generation: 0, breakpoints: BTreeMap::new(), exception_filters: Vec::new(),
            supported_filters: Vec::new(), threads: Vec::new(), stop: None, frames: Vec::new(), total_frames: None,
            selected: 0, scopes: Vec::new(), nodes: HashMap::new(), expanded: HashSet::new(), opened_default: false,
            console: VecDeque::new(), watches: Vec::new(), exit_code: None, revision: 0, said: 0, attached: false,
        };
        d.request("initialize", json!({
            "clientID": "lenz", "clientName": "Lenz", "adapterID": "rdbg", "pathFormat": "path",
            "linesStartAt1": true, "columnsStartAt1": true, "supportsVariableType": true,
        }), Pending::Initialize);
        d
    }

    /// A session for a program already running under the debug gem (`rdbg --open`, `RUBY_DEBUG_OPEN`): it attaches,
    /// and the program goes on as soon as the configuration is done.
    pub fn attach() -> Self {
        Self { attached: true, ..Self::new() }
    }

    /// Whether this session attached to a running program (ending it detaches; the program goes on).
    pub fn attached(&self) -> bool {
        self.attached
    }

    fn request(&mut self, command: &str, arguments: Value, pending: Pending) {
        self.seq += 1;
        self.pending.insert(self.seq, pending);
        self.outbox.push(json!({"seq": self.seq, "type": "request", "command": command, "arguments": arguments}));
    }

    fn changed(&mut self) {
        self.revision += 1;
    }

    fn say(&mut self, kind: ConsoleKind, text: &str) {
        if self.console.len() >= CONSOLE_LIMIT { self.console.pop_front(); }
        self.console.push_back(ConsoleLine { kind, text: bounded(text) });
        self.said += 1;
        self.changed();
    }

    /// The requests to send now, in order.
    pub fn take_outbox(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.outbox)
    }

    /// Bumped whenever anything shown may have changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn stop(&self) -> Option<&Stop> {
        self.stop.as_ref()
    }

    pub fn exit_code(&self) -> Option<i64> {
        self.exit_code
    }

    pub fn threads(&self) -> &[Thread] {
        &self.threads
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// Frames the adapter has beyond those fetched.
    pub fn more_frames(&self) -> usize {
        self.total_frames.map_or(0, |t| t.saturating_sub(self.frames.len()))
    }

    pub fn selected_frame(&self) -> Option<&Frame> {
        self.frames.get(self.selected)
    }

    pub fn selected_index(&self) -> usize {
        self.selected
    }

    pub fn console(&self) -> impl ExactSizeIterator<Item = &ConsoleLine> + DoubleEndedIterator {
        self.console.iter()
    }

    /// How many console lines were ever added: the newest `n` of them are the last `n` of [`Self::console`].
    pub fn console_count(&self) -> u64 {
        self.said
    }

    pub fn watches(&self) -> &[Watch] {
        &self.watches
    }

    /// The exception filters the adapter offers: (id, label).
    pub fn exception_filters(&self) -> &[(String, String)] {
        &self.supported_filters
    }

    pub fn breakpoints(&self, path: &Path) -> &[Breakpoint] {
        self.breakpoints.get(path).map_or(&[], |b| &b.list)
    }

    /// A note from the owner (the program's start, a refusal), shown in the console.
    pub fn note(&mut self, text: &str) {
        self.say(ConsoleKind::Info, text);
    }

    /// Replace `path`'s breakpoints. Sent at once when the adapter is ready, else with the configuration.
    pub fn set_breakpoints(&mut self, path: &Path, specs: Vec<Spec>) {
        let entry = self.breakpoints.entry(path.to_path_buf()).or_insert(Breakpoints { list: Vec::new(), version: 0 });
        if entry.list.iter().map(|b| &b.spec).eq(specs.iter()) { return }
        // Keep what is known about breakpoints that stay, until the adapter answers.
        let old = std::mem::take(&mut entry.list);
        entry.list = specs.into_iter().map(|spec| {
            old.iter().find(|b| b.spec == spec).cloned().unwrap_or(Breakpoint { spec, id: None, verified: None, line: None, message: None })
        }).collect();
        entry.version += 1;
        if self.initialized && self.status != Status::Ended { self.send_breakpoints(path.to_path_buf()); }
        self.changed();
    }

    fn send_breakpoints(&mut self, path: PathBuf) {
        let Some(b) = self.breakpoints.get(&path) else { return };
        let list: Vec<Value> = b.list.iter().map(|b| {
            let mut v = json!({"line": b.spec.line});
            if let Some(c) = &b.spec.condition { v["condition"] = json!(c) }
            if let Some(c) = &b.spec.hit_condition { v["hitCondition"] = json!(c) }
            if let Some(m) = &b.spec.log_message { v["logMessage"] = json!(m) }
            v
        }).collect();
        let version = b.version;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.request("setBreakpoints", json!({"source": {"path": path, "name": name}, "breakpoints": list}), Pending::Breakpoints { path, version });
    }

    /// Stop on exceptions of these filter ids (the debug gem: `any`, `RuntimeError`).
    pub fn set_exception_filters(&mut self, filters: Vec<String>) {
        if self.exception_filters == filters { return }
        self.exception_filters = filters;
        if self.initialized && self.status != Status::Ended { self.send_exceptions(); }
        self.changed();
    }

    fn send_exceptions(&mut self) {
        let filters = self.exception_filters.clone();
        self.request("setExceptionBreakpoints", json!({"filters": filters}), Pending::Exceptions);
    }

    fn thread(&self) -> Option<i64> {
        self.stop.as_ref().map(|s| s.thread)
    }

    /// Continue after a stop.
    pub fn resume(&mut self) -> bool {
        let Some(thread) = self.thread().filter(|_| self.status == Status::Stopped) else { return false };
        self.request("continue", json!({"threadId": thread}), Pending::Control);
        self.running();
        true
    }

    pub fn step(&mut self, step: Step) -> bool {
        let Some(thread) = self.thread().filter(|_| self.status == Status::Stopped) else { return false };
        let command = match step { Step::Over => "next", Step::Into => "stepIn", Step::Out => "stepOut" };
        self.request(command, json!({"threadId": thread}), Pending::Control);
        self.running();
        true
    }

    /// Stop the running program wherever it is.
    pub fn pause(&mut self) -> bool {
        if self.status != Status::Running { return false }
        let thread = self.threads.first().map_or(1, |t| t.id);
        self.request("pause", json!({"threadId": thread}), Pending::Control);
        true
    }

    /// End the session; `terminate` also ends the program.
    pub fn disconnect(&mut self, terminate: bool) {
        if self.status == Status::Ended { return }
        self.request("disconnect", json!({"terminateDebuggee": terminate, "restart": false}), Pending::Disconnect);
    }

    /// The connection closed: whatever was pending will not be answered.
    pub fn closed(&mut self) {
        self.pending.clear();
        if self.status != Status::Ended {
            self.ended();
        }
    }

    fn ended(&mut self) {
        self.status = Status::Ended;
        self.generation += 1;
        self.clear_stop();
        self.changed();
    }

    fn running(&mut self) {
        self.status = Status::Running;
        self.generation += 1;
        self.clear_stop();
        self.changed();
    }

    fn clear_stop(&mut self) {
        self.stop = None;
        self.frames.clear();
        self.total_frames = None;
        self.selected = 0;
        self.scopes.clear();
        self.nodes.clear();
        for w in &mut self.watches { w.value = None; }
    }

    /// Evaluate `expression` in the selected frame (or globally while running), its result going to the console.
    /// Lines starting with `,` are the debug gem's own commands (`,info`).
    pub fn evaluate(&mut self, expression: &str) {
        let expression = expression.trim();
        if expression.is_empty() || self.status == Status::Ended { return }
        self.say(ConsoleKind::Input, expression);
        let mut args = json!({"expression": expression, "context": "repl"});
        if let Some(f) = self.selected_frame() { args["frameId"] = json!(f.id) }
        let generation = self.generation;
        self.request("evaluate", args, Pending::Evaluate { generation, purpose: Purpose::Console });
    }

    pub fn add_watch(&mut self, expression: &str) {
        let expression = expression.trim();
        if expression.is_empty() || self.watches.iter().any(|w| w.expression == expression) { return }
        self.watches.push(Watch { expression: expression.to_owned(), value: None });
        let i = self.watches.len() - 1;
        self.evaluate_watch(i);
        self.changed();
    }

    pub fn remove_watch(&mut self, index: usize) {
        if index < self.watches.len() {
            self.watches.remove(index);
            // Answers in flight name watches by index: re-ask the rest.
            self.evaluate_watches();
            self.changed();
        }
    }

    fn evaluate_watch(&mut self, i: usize) {
        if self.status != Status::Stopped { return }
        let Some(frame) = self.selected_frame().map(|f| f.id) else { return };
        let expression = self.watches[i].expression.clone();
        let generation = self.generation;
        self.request("evaluate", json!({"expression": expression, "context": "watch", "frameId": frame}), Pending::Evaluate { generation, purpose: Purpose::Watch(i) });
    }

    fn evaluate_watches(&mut self) {
        // A new generation for watch answers is not needed: each answer names its index and this stop.
        for i in 0..self.watches.len() {
            self.watches[i].value = None;
            self.evaluate_watch(i);
        }
    }

    /// Show the variables of frame `index` (and move the editor there: the owner reads [`Self::selected_frame`]).
    pub fn select_frame(&mut self, index: usize) -> bool {
        if self.status != Status::Stopped || index >= self.frames.len() || index == self.selected { return false }
        self.selected = index;
        // A frame's scopes and variables have their own references: start its tree afresh, same generation.
        self.scopes.clear();
        self.nodes.clear();
        let frame = self.frames[index].id;
        let generation = self.generation;
        self.request("scopes", json!({"frameId": frame}), Pending::Scopes { generation, frame });
        self.evaluate_watches();
        self.changed();
        true
    }

    /// Ask for the frames past those fetched.
    pub fn load_more_frames(&mut self) {
        let (Some(thread), true) = (self.thread(), self.more_frames() > 0) else { return };
        let start = self.frames.len();
        let generation = self.generation;
        self.request("stackTrace", json!({"threadId": thread, "startFrame": start, "levels": FRAME_PAGE}), Pending::StackTrace { generation, start });
    }

    /// Open or close the node at `key` (from [`VariableRow::key`]); opening fetches its children once.
    pub fn toggle(&mut self, key: &[String]) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_vec());
            self.fetch_open();
        }
        self.changed();
    }

    /// Ask for the children of every open node whose children are not here yet.
    fn fetch_open(&mut self) {
        if self.status != Status::Stopped { return }
        let mut wanted = Vec::new();
        let mut path = Vec::new();
        for s in &self.scopes {
            path.clear();
            path.push(s.name.clone());
            self.collect_wanted(s.reference, &mut path, &mut wanted);
        }
        let generation = self.generation;
        for reference in wanted {
            self.nodes.insert(reference, Children::Loading);
            self.request("variables", json!({"variablesReference": reference}), Pending::Variables { generation, reference });
        }
    }

    fn collect_wanted(&self, reference: i64, path: &mut Vec<String>, wanted: &mut Vec<i64>) {
        if reference <= 0 || !self.expanded.contains(path.as_slice()) { return }
        match self.nodes.get(&reference) {
            None => wanted.push(reference),
            Some(Children::Loaded(children)) => {
                for c in children.iter().take(CHILD_LIMIT) {
                    path.push(c.name.clone());
                    self.collect_wanted(c.reference, path, wanted);
                    path.pop();
                }
            }
            Some(Children::Loading | Children::Failed(_)) => {}
        }
    }

    /// The first scope's variables (a frame's locals) as fetched: name and value. Empty until they arrive.
    pub fn locals(&self) -> Vec<(&str, &str)> {
        let Some(s) = self.scopes.first() else { return Vec::new() };
        match self.nodes.get(&s.reference) {
            Some(Children::Loaded(children)) => children.iter().map(|c| (c.name.as_str(), c.value.as_str())).collect(),
            _ => Vec::new(),
        }
    }

    /// The variables tree as rows: each scope, and below each open node its children.
    pub fn variable_rows(&self) -> Vec<VariableRow> {
        let mut rows = Vec::new();
        let mut path = Vec::new();
        for s in &self.scopes {
            path.clear();
            path.push(s.name.clone());
            let fold = self.fold(s.reference, &path);
            rows.push(VariableRow { depth: 0, name: s.name.clone(), value: String::new(), kind: None, fold, key: path.clone() });
            self.push_children(s.reference, &mut path, 1, &mut rows);
        }
        rows
    }

    fn fold(&self, reference: i64, path: &[String]) -> Fold {
        if reference <= 0 { return Fold::Leaf }
        if !self.expanded.contains(path) { return Fold::Closed }
        match self.nodes.get(&reference) {
            Some(Children::Loaded(_) | Children::Failed(_)) => Fold::Open,
            _ => Fold::Loading,
        }
    }

    fn push_children(&self, reference: i64, path: &mut Vec<String>, depth: u16, rows: &mut Vec<VariableRow>) {
        if reference <= 0 || !self.expanded.contains(path.as_slice()) { return }
        match self.nodes.get(&reference) {
            Some(Children::Loaded(children)) => {
                for c in children.iter().take(CHILD_LIMIT) {
                    path.push(c.name.clone());
                    let fold = self.fold(c.reference, path);
                    rows.push(VariableRow { depth, name: c.name.clone(), value: c.value.clone(), kind: c.kind.clone(), fold, key: path.clone() });
                    self.push_children(c.reference, path, depth + 1, rows);
                    path.pop();
                }
                if children.len() > CHILD_LIMIT {
                    let mut key = path.clone();
                    key.push(String::new());
                    rows.push(VariableRow { depth, name: format!("… {} more", children.len() - CHILD_LIMIT), value: String::new(), kind: None, fold: Fold::Leaf, key });
                }
            }
            Some(Children::Failed(e)) => {
                let mut key = path.clone();
                key.push(String::new());
                rows.push(VariableRow { depth, name: e.clone(), value: String::new(), kind: None, fold: Fold::Leaf, key });
            }
            Some(Children::Loading) | None => {}
        }
    }

    /// Feed one message from the adapter.
    pub fn handle(&mut self, message: &Value) {
        match message.get("type").and_then(Value::as_str) {
            Some("response") => self.response(message),
            Some("event") => self.event(message),
            _ => {}
        }
    }

    fn response(&mut self, m: &Value) {
        let Some(pending) = m.get("request_seq").and_then(Value::as_i64).and_then(|s| self.pending.remove(&s)) else { return };
        let ok = m.get("success").and_then(Value::as_bool).unwrap_or(false);
        let body = m.get("body").cloned().unwrap_or(Value::Null);
        let message = string(m, "message").unwrap_or_else(|| "Failed".into());
        match pending {
            Pending::Initialize => {
                if !ok { return self.refused("initialize", &message) }
                self.supported_filters = body.get("exceptionBreakpointFilters").and_then(Value::as_array).map(|a| a.iter().filter_map(|f| {
                    Some((string(f, "filter")?, string(f, "label").unwrap_or_default()))
                }).collect()).unwrap_or_default();
                // Lenz starts the program itself: `launch` runs it without stopping at its first line.
                if self.attached { self.request("attach", json!({"nonstop": true}), Pending::Launch) }
                else { self.request("launch", json!({}), Pending::Launch) }
            }
            Pending::Launch => if !ok { self.refused("launch", &message) },
            Pending::Breakpoints { path, version } => {
                let Some(entry) = self.breakpoints.get_mut(&path).filter(|e| e.version == version) else { return };
                if !ok {
                    for b in &mut entry.list { b.verified = Some(false); b.message = Some(message.clone()); }
                } else if let Some(answers) = body.get("breakpoints").and_then(Value::as_array) {
                    for (b, a) in entry.list.iter_mut().zip(answers) {
                        b.id = a.get("id").and_then(Value::as_i64);
                        b.verified = Some(a.get("verified").and_then(Value::as_bool).unwrap_or(false));
                        b.line = a.get("line").and_then(Value::as_u64).map(|l| l as u32).filter(|&l| l != b.spec.line);
                        b.message = string(a, "message");
                    }
                }
                self.changed();
            }
            Pending::Exceptions => if !ok { self.refused("setExceptionBreakpoints", &message) },
            Pending::ConfigurationDone => {
                if !ok { return self.refused("configurationDone", &message) }
                if self.status == Status::Starting { self.status = Status::Running; self.changed(); }
            }
            Pending::Threads => {
                if !ok { return }
                self.threads = body.get("threads").and_then(Value::as_array).map(|a| a.iter().filter_map(|t| {
                    Some(Thread { id: t.get("id")?.as_i64()?, name: string(t, "name").unwrap_or_default() })
                }).collect()).unwrap_or_default();
                self.changed();
            }
            Pending::StackTrace { generation, start } => {
                if generation != self.generation || self.frames.len() != start { return }
                if !ok { return self.refused("stackTrace", &message) }
                let frames = body.get("stackFrames").and_then(Value::as_array).cloned().unwrap_or_default();
                self.frames.extend(frames.iter().filter_map(|f| Some(Frame {
                    id: f.get("id")?.as_i64()?,
                    name: string(f, "name").unwrap_or_default(),
                    path: f.get("source").and_then(|s| s.get("path")).and_then(Value::as_str).map(PathBuf::from),
                    line: f.get("line").and_then(Value::as_u64).unwrap_or(0) as u32,
                })));
                self.total_frames = body.get("totalFrames").and_then(Value::as_u64).map(|n| n as usize).or(self.total_frames);
                if start == 0 {
                    if let Some(frame) = self.frames.first().map(|f| f.id) {
                        self.request("scopes", json!({"frameId": frame}), Pending::Scopes { generation, frame });
                    }
                    self.evaluate_watches();
                }
                self.changed();
            }
            Pending::Scopes { generation, frame } => {
                if generation != self.generation || self.selected_frame().map(|f| f.id) != Some(frame) { return }
                if !ok { return self.refused("scopes", &message) }
                self.scopes = body.get("scopes").and_then(Value::as_array).map(|a| a.iter().filter_map(|s| Some(Scope {
                    name: string(s, "name")?,
                    reference: s.get("variablesReference")?.as_i64()?,
                })).collect()).unwrap_or_default();
                if !self.opened_default && let Some(first) = self.scopes.first() {
                    self.expanded.insert(vec![first.name.clone()]);
                    self.opened_default = true;
                }
                self.fetch_open();
                self.changed();
            }
            Pending::Variables { generation, reference } => {
                if generation != self.generation { return }
                let children = if ok {
                    Children::Loaded(body.get("variables").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| Some(Variable {
                        name: string(v, "name")?,
                        value: bounded(v.get("value").and_then(Value::as_str).unwrap_or_default()),
                        kind: string(v, "type").filter(|t| !t.is_empty()),
                        reference: v.get("variablesReference").and_then(Value::as_i64).unwrap_or(0),
                    })).collect()).unwrap_or_default())
                } else {
                    Children::Failed(message)
                };
                // Only a node still asked for (a frame change clears them).
                if let Some(slot) = self.nodes.get_mut(&reference) {
                    *slot = children;
                    self.fetch_open();
                    self.changed();
                }
            }
            Pending::Evaluate { generation, purpose } => {
                let result = body.get("result").and_then(Value::as_str).map(str::to_owned);
                match purpose {
                    Purpose::Console => {
                        match (ok, result) {
                            (true, Some(r)) => self.say(ConsoleKind::Result, &r),
                            (true, None) => {}
                            (false, _) => self.say(ConsoleKind::Error, &message),
                        }
                        // An evaluation can change variables (`x = 1`): fetch the open tree again.
                        if self.status == Status::Stopped && generation == self.generation {
                            self.nodes.clear();
                            self.fetch_open();
                            self.evaluate_watches();
                        }
                    }
                    Purpose::Watch(i) => {
                        if generation != self.generation { return }
                        if let Some(w) = self.watches.get_mut(i) {
                            w.value = Some(if ok { Ok(bounded(&result.unwrap_or_default())) } else { Err(message) });
                            self.changed();
                        }
                    }
                }
            }
            Pending::Control => {
                if !ok { self.say(ConsoleKind::Error, &message) }
            }
            Pending::Disconnect => {}
        }
    }

    fn refused(&mut self, request: &str, message: &str) {
        self.say(ConsoleKind::Error, &format!("{request} failed: {message}"));
    }

    fn event(&mut self, m: &Value) {
        let body = m.get("body").cloned().unwrap_or(Value::Null);
        match m.get("event").and_then(Value::as_str).unwrap_or_default() {
            "initialized" => {
                self.initialized = true;
                let paths: Vec<PathBuf> = self.breakpoints.keys().cloned().collect();
                for p in paths { self.send_breakpoints(p) }
                self.send_exceptions();
                self.request("configurationDone", json!({}), Pending::ConfigurationDone);
                self.configured = true;
            }
            "stopped" => {
                self.generation += 1;
                self.clear_stop();
                self.status = Status::Stopped;
                let thread = body.get("threadId").and_then(Value::as_i64).unwrap_or(1);
                self.stop = Some(Stop {
                    thread,
                    reason: string(&body, "reason").unwrap_or_default(),
                    description: string(&body, "text").or_else(|| string(&body, "description")).map(|d| bounded(d.trim())),
                });
                let generation = self.generation;
                self.request("threads", json!({}), Pending::Threads);
                self.request("stackTrace", json!({"threadId": thread, "startFrame": 0, "levels": FRAME_PAGE}), Pending::StackTrace { generation, start: 0 });
                self.changed();
            }
            "continued" => {
                if self.status == Status::Stopped { self.running() }
            }
            "output" => {
                let category = string(&body, "category").unwrap_or_default();
                if category == "telemetry" { return }
                let text = string(&body, "output").unwrap_or_default();
                let text = text.strip_suffix('\n').unwrap_or(&text);
                if !text.is_empty() { self.say(ConsoleKind::Output, text) }
            }
            "breakpoint" => {
                let Some(b) = body.get("breakpoint") else { return };
                let Some(id) = b.get("id").and_then(Value::as_i64) else { return };
                for entry in self.breakpoints.values_mut() {
                    for bp in entry.list.iter_mut().filter(|bp| bp.id == Some(id)) {
                        if let Some(v) = b.get("verified").and_then(Value::as_bool) { bp.verified = Some(v) }
                        if let Some(l) = b.get("line").and_then(Value::as_u64) { bp.line = Some(l as u32).filter(|&l| l != bp.spec.line) }
                    }
                }
                self.changed();
            }
            "exited" => {
                self.exit_code = body.get("exitCode").and_then(Value::as_i64);
                self.changed();
            }
            "terminated" => self.ended(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
