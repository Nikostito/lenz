use super::*;
use crate::session::{DebugCommand, DebugMark};
use crate::terminal::Command as T;
use serde_json::{Value, json};
use std::io::BufReader;

const SCRIPT: &str = "a = 1\nb = 2\nc = a + b\nputs c\n";

fn caret_to(s: &mut Session, line: usize) {
    let at = s.state().current_source().unwrap().line_range(line).unwrap().start;
    s.dispatch(Command::Select(Selection { anchor: at, head: at }));
}

fn marks(s: &Session) -> Vec<(usize, char)> {
    let tab = s.state().active().unwrap().id();
    s.state().debug_marks(tab, 0..100).into_iter().map(|(l, m)| (l, m.glyph())).collect()
}

/// `settle`, saying on timeout what the debugger, the messages and the terminal show.
fn wait(s: &mut Session, what: &str, done: impl Fn(&Session) -> bool) {
    let rx = s.completions();
    let until = std::time::Instant::now() + Duration::from_secs(15);
    while !done(s) {
        if std::time::Instant::now() > until {
            let console: Vec<String> = s.state().debug().map(|d| d.debugger.console().map(|l| l.text.clone()).collect()).unwrap_or_default();
            let tab = s.state().terminal().active().map(|t| (t.label().to_owned(), t.running(), t.exit().map(|e| e.to_string()), t.error().map(str::to_owned)));
            panic!("timed out waiting for {what}: console {console:?}, messages {:?}, terminal {tab:?}, status {:?}", s.state().messages, s.state().debug().map(|d| d.debugger.status().clone()));
        }
        if let Ok(c) = rx.recv_blocking_timeout() { s.dispatch(c); }
    }
}

fn open_file(s: &mut Session, path: &Path) {
    s.dispatch(Command::Open(path.to_owned()));
    wait(s, "the file to open", |s| s.state().current_source().is_some_and(|d| d.source() == path));
}

fn result_texts(s: &Session) -> Vec<String> {
    s.state().results().map(|r| r.hits().iter().map(|h| h.text.to_string()).collect()).unwrap_or_default()
}

#[test]
fn breakpoints_toggle_in_the_gutter_follow_edits_and_explain_themselves() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("app/x.rb", SCRIPT), ("notes.txt", "x\n")], "app/x.rb");
    let tab = s.state().active().unwrap().id();
    assert!(s.state().has_debug_column(tab));
    assert_eq!(s.disabled(CommandId::ClearBreakpoints), Some("There are no breakpoints"));
    assert_eq!(s.disabled(CommandId::Resume), Some("The program is not stopped in the debugger"));
    assert_eq!(s.disabled(CommandId::ShowDebugger), Some("Nothing was debugged yet and there are no breakpoints"));
    assert_eq!(s.disabled(CommandId::Relaunch), Some("Nothing was run yet"));
    assert_eq!(s.disabled(CommandId::RunCurrentFile), None);

    caret_to(&mut s, 1);
    s.dispatch(Command::ToggleBreakpoint { line: None });
    s.dispatch(Command::ToggleBreakpoint { line: Some(3) });
    assert_eq!(marks(&s), [(1, '●'), (3, '●')]);
    assert_eq!(s.state().debug_mark_tooltip(tab, 1).as_deref(), Some("Breakpoint; click to remove"));
    assert_eq!(s.disabled(CommandId::ClearBreakpoints), None);

    // Two lines typed above move both down; the line's own text stays its anchor.
    caret_to(&mut s, 0);
    s.enable_text_input_for_test();
    s.dispatch(Command::InsertText { text: "# one\n# two\n".into(), kind: crate::text::EditKind::Typing });
    assert_eq!(marks(&s), [(3, '●'), (5, '●')]);
    s.dispatch(Command::ToggleBreakpoint { line: Some(5) });
    assert_eq!(marks(&s), [(3, '●')]);

    // A text file has no column until it has a breakpoint.
    open_file(&mut s, &d.path().join("notes.txt"));
    let notes = s.state().active().unwrap().id();
    assert!(!s.state().has_debug_column(notes));
    assert_eq!(s.disabled(CommandId::RunCurrentFile), Some("The active file is not a saved Ruby file"));
    s.dispatch(Command::ToggleBreakpoint { line: Some(0) });
    assert!(s.state().has_debug_column(notes));
    s.dispatch(Command::ClearBreakpoints);
    assert!(s.state().breakpoints().is_empty());
}

#[test]
fn the_run_and_debug_menus_hold_their_commands_and_choosers_list_configurations() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join(".lenz")).unwrap();
    std::fs::write(d.path().join(crate::run_config::FILE), "[[configuration]]\nname = \"Seed\"\nkind = \"rake\"\ntask = \"db:seed\"\n").unwrap();
    let mut s = project_with(d.path(), &[("app/x.rb", SCRIPT)], "app/x.rb");
    let menu = |g| CommandId::ALL.iter().copied().filter(|id| id.group() == g).collect::<Vec<_>>();
    assert!(menu(crate::actions::CommandGroup::Run).contains(&CommandId::DebugConfiguration));
    assert_eq!(menu(crate::actions::CommandGroup::Debug).first(), Some(&CommandId::ToggleBreakpoint));
    assert_eq!(s.action(CommandId::DebugConfiguration), crate::actions::CatalogAction::Interface(crate::actions::InterfaceAction::Choose(crate::navigation::Scope::Debug)));
    assert_eq!(s.key_hint(CommandId::ToggleBreakpoint).as_deref(), Some("Ctrl+F8"));
    assert_eq!(s.key_hint(CommandId::StepOver).as_deref(), Some("F6"));

    s.dispatch(Command::SearchEverywhere { scope: crate::navigation::Scope::Run, query: String::new() });
    settle(&mut s, |s| s.state().navigation().is_some_and(|n| !n.pending));
    let rows: Vec<(String, String)> = s.state().navigation().unwrap().rows.iter().map(|r| (r.label.clone(), r.detail.clone())).collect();
    assert_eq!(rows, [("Seed".into(), "rake db:seed".into()), ("Ruby: app/x.rb".into(), "ruby app/x.rb".into())]);
    assert!(s.navigation_status().contains("Enter runs"));

    s.dispatch(Command::SearchEverywhere { scope: crate::navigation::Scope::Evaluate, query: "a + 1".into() });
    settle(&mut s, |s| s.state().navigation().is_some_and(|n| !n.pending && !n.rows.is_empty()));
    let revision = s.state().navigation().unwrap().revision;
    let Some(crate::navigation::Chosen::Command(c)) = s.navigation_choice(revision, 0) else { panic!("no evaluate row") };
    assert_eq!(c, Command::Debug(DebugCommand::Evaluate("a + 1".into())));
}

#[test]
fn edit_run_configurations_creates_the_file_from_what_was_detected_and_opens_it() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("app/x.rb", SCRIPT)], "app/x.rb");
    s.dispatch(Command::EditRunConfigurations);
    let file = d.path().join(crate::run_config::FILE);
    settle(&mut s, |s| s.state().current_source().is_some_and(|d| d.source() == file));
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("# Lenz Run Configurations"));
    // An existing file is opened as it is.
    std::fs::write(&file, "[[configuration]]\nname = \"Mine\"\nkind = \"rails-console\"\n").unwrap();
    s.dispatch(Command::EditRunConfigurations);
    assert!(std::fs::read_to_string(&file).unwrap().contains("Mine"));
}

#[test]
fn a_missing_debug_gem_or_configuration_is_refused_with_its_reason() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("Gemfile", "gem \"rails\"\n"), ("Gemfile.lock", "GEM\n  specs:\n    rails (8.1.0)\n"), ("app/x.rb", SCRIPT)], "app/x.rb");
    s.dispatch(Command::LaunchFile { debug: true });
    assert!(s.state().messages.iter().any(|m| m.contains("gem \"debug\"")), "{:?}", s.state().messages);
    assert!(s.state().debug().is_none());
    s.dispatch(Command::Launch { name: "Nope".into(), debug: false });
    assert!(s.state().messages.iter().any(|m| m.contains("no configuration named “Nope”")));
}

/// A configuration that runs `bin/app` (a shell script) with `bin/` first on PATH, where Debug finds a stand-in
/// `rdbg` that only waits: the test itself is the debug adapter, on the socket path `rdbg` was given.
#[cfg(target_os = "linux")]
fn project_with_fake_rdbg(root: &Path) -> Session {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::create_dir_all(root.join(".lenz")).unwrap();
    for (name, text) in [("bin/app", "#!/bin/sh\necho app ran > \"$(dirname \"$0\")/../ran\"\n"), ("bin/rdbg", "#!/bin/sh\nexec sleep 30\n")] {
        std::fs::write(root.join(name), text).unwrap();
        std::fs::set_permissions(root.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap_or_default());
    std::fs::write(root.join(crate::run_config::FILE), format!("[[configuration]]\nname = \"App\"\nkind = \"command\"\nprogram = \"bin/app\"\nenv = {{ PATH = \"{path}\" }}\n")).unwrap();
    project_with(root, &[("app/x.rb", SCRIPT)], "app/x.rb")
}

#[cfg(target_os = "linux")]
#[test]
fn run_starts_a_configuration_in_the_run_tab_and_reports_its_end() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with_fake_rdbg(d.path());
    s.dispatch(Command::Launch { name: "App".into(), debug: false });
    assert_eq!(s.state().terminal().active().map(|t| t.label().to_owned()).as_deref(), Some("App"));
    settle(&mut s, |s| s.state().messages.iter().any(|m| m.starts_with("App ended")));
    assert_eq!(std::fs::read_to_string(d.path().join("ran")).unwrap(), "app ran\n");
    assert_eq!(s.disabled(CommandId::StopLaunch), Some("Nothing is running"));
    assert_eq!(s.disabled(CommandId::Relaunch), None);
    std::fs::remove_file(d.path().join("ran")).unwrap();
    s.dispatch(Command::Relaunch);
    settle(&mut s, |s| s.state().messages.iter().filter(|m| m.starts_with("App ended")).count() == 2);
    assert!(d.path().join("ran").exists());
}

#[cfg(target_os = "linux")]
struct Adapter {
    input: BufReader<std::os::unix::net::UnixStream>,
    output: std::os::unix::net::UnixStream,
    seq: i64,
}

#[cfg(target_os = "linux")]
impl Adapter {
    fn read(&mut self) -> Value {
        let mut stray = 0;
        match debug_core::wire::read_message(&mut self.input, &mut stray) {
            debug_core::wire::Read::Message(m) => m,
            other => panic!("adapter: {other:?}"),
        }
    }
    fn send(&mut self, mut v: Value) {
        self.seq += 1;
        v["seq"] = json!(self.seq);
        debug_core::wire::write_message(&mut self.output, &v).unwrap();
    }
    fn reply(&mut self, request: &Value, body: Value) {
        self.send(json!({"type": "response", "request_seq": request["seq"], "command": request["command"], "success": true, "body": body}));
    }
    /// Read a request, check its command, answer it.
    fn expect(&mut self, command: &str, body: Value) -> Value {
        let r = self.read();
        assert_eq!(r["command"], command, "{r}");
        self.reply(&r, body);
        r
    }
    fn stop_at(&mut self, file: &Path, line: u32, reason: &str) {
        self.send(json!({"type": "event", "event": "stopped", "body": {"reason": reason, "threadId": 1, "allThreadsStopped": true}}));
        self.expect("threads", json!({"threads": [{"id": 1, "name": "#1 main"}]}));
        self.expect("stackTrace", json!({"stackFrames": [{"id": 1, "name": "<main>", "line": line, "source": {"path": file}}], "totalFrames": 1}));
        self.expect("scopes", json!({"scopes": [{"name": "Local variables", "variablesReference": 7}]}));
        self.expect("variables", json!({"variables": [{"name": "a", "value": "1", "type": "Integer", "variablesReference": 0}]}));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn debug_connects_stops_at_a_breakpoint_opens_its_line_and_steps_evaluates_and_stops() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let mut s = project_with_fake_rdbg(&root);
    let file = root.join("app/x.rb");
    s.dispatch(Command::ToggleBreakpoint { line: Some(1) });
    open_file(&mut s, &root.join(crate::run_config::FILE));

    s.dispatch(Command::Launch { name: "App".into(), debug: true });
    let tab = s.state().terminal().active().unwrap();
    assert_eq!(tab.label(), "Debug App");
    let args: Vec<String> = tab.program().unwrap().args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let socket = PathBuf::from(args.iter().find_map(|a| a.strip_prefix("--sock-path=")).expect("a socket path"));
    assert_eq!(args[args.len() - 1], root.join("bin/app").to_string_lossy());
    assert_eq!(s.state().results().map(|r| r.results_kind()), Some(ResultsKind::Debug), "the debug view shows at once");

    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let script_file = file.clone();
    let adapter = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut a = Adapter { input: BufReader::new(stream.try_clone().unwrap()), output: stream, seq: 0 };
        let init = a.read();
        assert_eq!((init["command"].as_str(), init["arguments"]["clientID"].as_str()), (Some("initialize"), Some("lenz")));
        a.reply(&init, json!({"exceptionBreakpointFilters": [{"filter": "any", "label": "rescue any exception"}]}));
        a.send(json!({"type": "event", "event": "initialized"}));
        a.expect("launch", Value::Null);
        let bp = a.expect("setBreakpoints", json!({"breakpoints": [{"id": 1, "verified": true, "line": 2}]}));
        assert_eq!((bp["arguments"]["source"]["path"].as_str(), &bp["arguments"]["breakpoints"]), (script_file.to_str(), &json!([{"line": 2}])));
        a.expect("setExceptionBreakpoints", Value::Null);
        a.expect("configurationDone", Value::Null);
        a.stop_at(&script_file, 2, "breakpoint");
        // Step Over, then stopped on line 3.
        a.expect("next", Value::Null);
        a.stop_at(&script_file, 3, "step");
        let e = a.expect("evaluate", json!({"result": "2", "variablesReference": 0}));
        assert_eq!((e["arguments"]["expression"].as_str(), e["arguments"]["context"].as_str(), e["arguments"]["frameId"].as_i64()), (Some("a + 1"), Some("repl"), Some(1)));
        // The evaluation may have changed variables: they are asked again.
        a.expect("variables", json!({"variables": [{"name": "a", "value": "1", "type": "Integer", "variablesReference": 0}]}));
        let stop = a.expect("disconnect", Value::Null);
        assert_eq!(stop["arguments"]["terminateDebuggee"], true);
        a.send(json!({"type": "event", "event": "terminated"}));
    });

    let at_line = |s: &Session, line: usize| s.state().active().is_some_and(|t| t.source == file) && s.caret_line(s.state().active().unwrap()) == Some(line);
    wait(&mut s, "the stop at line 2", |s| at_line(s, 1) && s.state().debug().is_some_and(|d| d.debugger.variable_rows().iter().any(|r| r.name == "a")));
    let tab = s.state().active().unwrap().id();
    assert_eq!(s.state().debug_marks(tab, 0..10), [(1, DebugMark::Execution { on_breakpoint: true })]);
    assert!(s.state().debug_mark_tooltip(tab, 1).unwrap().starts_with("Stopped here (breakpoint)"));
    let texts = result_texts(&s);
    assert!(texts.contains(&"Frames".to_owned()) && texts.contains(&"➤ <main>".to_owned()) && texts.contains(&"      a = 1 (Integer)".to_owned()), "{texts:?}");
    let controls: Vec<&str> = s.results_controls().iter().map(|(_, l)| *l).collect();
    assert_eq!(controls, ["Resume", "Over", "Into", "Out", "Evaluate…", "Watch…", "Stop", "Hide", "×"]);
    assert_eq!(s.state().results().unwrap().location(texts.iter().position(|t| t == "➤ <main>").unwrap()).as_deref(), Some("app/x.rb:2"));

    s.dispatch(Command::Debug(DebugCommand::Step(debug_core::Step::Over)));
    assert_eq!(s.disabled(CommandId::StepOver), Some("The program is not stopped in the debugger"));
    wait(&mut s, "the step to line 3", |s| at_line(s, 2) && s.state().debug().is_some_and(|d| d.debugger.variable_rows().iter().any(|r| r.name == "a")));
    assert_eq!(s.state().debug_marks(tab, 0..10), [(1, DebugMark::Breakpoint { verified: Some(true), conditional: false, enabled: true }), (2, DebugMark::Execution { on_breakpoint: false })]);

    s.dispatch(Command::Debug(DebugCommand::Evaluate("a + 1".into())));
    settle(&mut s, |s| result_texts(s).contains(&"  2".to_owned()));
    assert!(result_texts(&s).contains(&"› a + 1".to_owned()));
    assert!(s.state().messages.iter().any(|m| m == "a + 1 = 2"), "the answer is said where it shows: {:?}", s.state().messages);

    s.dispatch(Command::StopLaunch);
    settle(&mut s, |s| s.state().debug().is_some_and(|d| *d.debugger.status() == debug_core::Status::Ended));
    adapter.join().unwrap();
    // The stand-in rdbg does not end its program as the real one does: Stop again stops the tab, which asks.
    s.dispatch(Command::StopLaunch);
    let ticket = s.state().terminal().prompt().unwrap().ticket;
    s.dispatch(Command::Terminal(T::Confirm { ticket, accept: true }));
    settle(&mut s, |s| s.disabled(CommandId::StopLaunch).is_some());
    assert!(s.state().debug_marks(tab, 0..10).iter().all(|(_, m)| matches!(m, DebugMark::Breakpoint { .. })));
}

#[test]
fn conditions_logpoints_and_disabling_change_the_caret_lines_breakpoint_and_the_view_lists_them() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("app/x.rb", SCRIPT)], "app/x.rb");
    let file = d.path().join("app/x.rb");
    caret_to(&mut s, 2);
    assert_eq!(s.disabled(CommandId::ToggleBreakpointEnabled), Some("There is no breakpoint on the caret's line"));
    assert_eq!(s.disabled(CommandId::EditBreakpointCondition), None);
    assert_eq!(s.key_hint(CommandId::EditBreakpointCondition).as_deref(), Some("Ctrl+Shift+F8"));

    // A condition typed in its chooser adds the breakpoint with it.
    s.dispatch(Command::SearchEverywhere { scope: crate::navigation::Scope::Condition, query: "c > 2".into() });
    settle(&mut s, |s| s.state().navigation().is_some_and(|n| !n.pending && !n.rows.is_empty()));
    let n = s.state().navigation().unwrap();
    assert_eq!(n.rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["c > 2"]);
    let Some(crate::navigation::Chosen::Command(c)) = s.navigation_choice(n.revision, 0) else { panic!("no row") };
    s.dispatch(c);
    assert_eq!(marks(&s), [(2, '◆')]);
    assert_eq!(s.state().breakpoints().at(&file, 2).unwrap().condition.as_deref(), Some("c > 2"));
    let tab = s.state().active().unwrap().id();
    assert!(s.state().debug_mark_tooltip(tab, 2).unwrap().starts_with("Breakpoint when c > 2"));

    // Opened again, it offers the current condition and a row that removes it.
    s.dispatch(Command::SearchEverywhere { scope: crate::navigation::Scope::Condition, query: String::new() });
    settle(&mut s, |s| s.state().navigation().is_some_and(|n| !n.pending && !n.rows.is_empty()));
    let labels: Vec<String> = s.state().navigation().unwrap().rows.iter().map(|r| r.label.clone()).collect();
    assert_eq!(labels, ["c > 2", "No condition: always stop"]);
    s.dispatch(Command::SetBreakpointCondition(None));
    assert_eq!(marks(&s), [(2, '●')]);

    s.dispatch(Command::SetLogpoint(Some("c={c}".into())));
    assert_eq!(s.state().breakpoints().at(&file, 2).unwrap().spec().log_message.as_deref(), Some("c={c}"));
    s.dispatch(Command::ToggleBreakpointEnabled);
    assert_eq!(marks(&s), [(2, '○')]);
    assert!(s.state().breakpoints().specs(&file).is_empty(), "a disabled breakpoint is not sent");

    // Show Debugger lists the breakpoints without a debug session; Enter on one opens its line.
    s.dispatch(Command::ToggleBreakpoint { line: Some(0) });
    assert_eq!(s.disabled(CommandId::ShowDebugger), None);
    s.dispatch(Command::Debug(DebugCommand::Show));
    let texts = result_texts(&s);
    assert_eq!(texts, ["Breakpoints", "●", "○ logs “c={c}” (disabled)"]);
    assert_eq!(s.state().results().unwrap().location(2).as_deref(), Some("app/x.rb:3"));
    caret_to(&mut s, 1);
    s.dispatch(Command::OpenResult(2));
    settle(&mut s, |s| s.caret_line(s.state().active().unwrap()) == Some(2));
}

#[test]
fn breakpoints_are_saved_for_the_project_and_restored_when_it_opens_again() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let mut s = project_with(&root, &[("app/x.rb", SCRIPT)], "app/x.rb");
    wait(&mut s, "the breakpoints file", |s| s.launches.file.is_some());
    caret_to(&mut s, 2);
    s.dispatch(Command::SetBreakpointCondition(Some("c > 2".into())));
    let file = s.launches.file.clone().unwrap();
    wait(&mut s, "the save", |_| std::fs::read_to_string(&file).is_ok_and(|t| t.contains("c > 2")));
    drop(s);
    // The file changed while Lenz was closed: two lines above the breakpoint's.
    std::fs::write(root.join("app/x.rb"), format!("# one\n# two\n{SCRIPT}")).unwrap();
    // The same private state as before (project_with keeps it in the project folder).
    let mut s = session(&root);
    s.dispatch(Command::OpenRoot(root.clone()));
    wait(&mut s, "the restore", |s| !s.state().breakpoints().is_empty());
    let b = &s.state().breakpoints().all()[0];
    assert_eq!((b.mark.source.as_ref(), b.condition.as_deref()), (root.join("app/x.rb").as_path(), Some("c > 2")));
    open_file(&mut s, &root.join("app/x.rb"));
    assert_eq!(marks(&s), [(4, '◆')], "found again by its line's text");
}

/// A stand-in debug gem that answers every request by its command, records them, and stops where it is told.
#[cfg(target_os = "linux")]
struct AutoAdapter {
    requests: Arc<std::sync::Mutex<Vec<Value>>>,
    stops: std::sync::mpsc::Sender<u32>,
}

#[cfg(target_os = "linux")]
impl AutoAdapter {
    fn serve(socket: PathBuf, file: PathBuf) -> Self {
        let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (stops, told) = std::sync::mpsc::channel::<u32>();
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let seen = requests.clone();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
            let mut a = Adapter { input: BufReader::new(stream.try_clone().unwrap()), output: stream, seq: 0 };
            let mut line = 1u32;
            loop {
                if let Ok(at) = told.try_recv() {
                    line = at;
                    a.send(json!({"type": "event", "event": "stopped", "body": {"reason": "breakpoint", "threadId": 1}}));
                }
                let mut stray = 0;
                let r = match debug_core::wire::read_message(&mut a.input, &mut stray) {
                    debug_core::wire::Read::Message(m) => m,
                    debug_core::wire::Read::Malformed => continue,
                    // A read timeout ends `read_message` too: look for a stop to send, then read again.
                    debug_core::wire::Read::End => if a.output.peer_addr().is_ok() { continue } else { return },
                };
                seen.lock().unwrap().push(r.clone());
                let body = match r["command"].as_str().unwrap() {
                    "initialize" => { a.reply(&r, json!({})); a.send(json!({"type": "event", "event": "initialized"})); continue }
                    "threads" => json!({"threads": [{"id": 1, "name": "main"}]}),
                    "stackTrace" => json!({"stackFrames": [{"id": 1, "name": "<main>", "line": line, "source": {"path": file}}], "totalFrames": 1}),
                    "scopes" => json!({"scopes": [{"name": "Local variables", "variablesReference": 7}]}),
                    "variables" => json!({"variables": [{"name": "a", "value": "1", "type": "Integer", "variablesReference": 0}]}),
                    "setBreakpoints" => json!({"breakpoints": r["arguments"]["breakpoints"].as_array().unwrap().iter().map(|b| json!({"verified": true, "line": b["line"]})).collect::<Vec<_>>()}),
                    "disconnect" => { a.reply(&r, Value::Null); a.send(json!({"type": "event", "event": "terminated"})); return }
                    _ => Value::Null,
                };
                a.reply(&r, body);
            }
        });
        Self { requests, stops }
    }

    fn commands(&self) -> Vec<String> {
        self.requests.lock().unwrap().iter().map(|r| r["command"].as_str().unwrap().to_owned()).collect()
    }

    fn breakpoint_lines(&self) -> Vec<Vec<u64>> {
        self.requests.lock().unwrap().iter().filter(|r| r["command"] == "setBreakpoints")
            .map(|r| r["arguments"]["breakpoints"].as_array().unwrap().iter().map(|b| b["line"].as_u64().unwrap()).collect()).collect()
    }
}

#[cfg(target_os = "linux")]
#[test]
fn run_to_cursor_continues_to_the_caret_line_and_lifts_its_breakpoint_at_the_next_stop() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let mut s = project_with_fake_rdbg(&root);
    let file = root.join("app/x.rb");
    s.dispatch(Command::ToggleBreakpoint { line: Some(1) });
    s.dispatch(Command::Launch { name: "App".into(), debug: true });
    let args: Vec<String> = s.state().terminal().active().unwrap().program().unwrap().args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let socket = PathBuf::from(args.iter().find_map(|a| a.strip_prefix("--sock-path=")).unwrap());
    let adapter = AutoAdapter::serve(socket, file.clone());
    wait(&mut s, "the configuration", |s| s.state().debug().is_some_and(|d| *d.debugger.status() == debug_core::Status::Running));
    assert_eq!(s.disabled(CommandId::RunToCursor), Some("The program is not stopped in the debugger"));
    adapter.stops.send(2).unwrap();
    let at_line = |s: &Session, line: usize| s.state().active().is_some_and(|t| t.source == file) && s.caret_line(s.state().active().unwrap()) == Some(line);
    wait(&mut s, "the stop at line 2", |s| at_line(s, 1) && s.state().debug().is_some_and(|d| !d.debugger.variable_rows().is_empty()));
    caret_to(&mut s, 3);
    s.dispatch(Command::Debug(DebugCommand::RunToCursor));
    wait(&mut s, "the continue", |_| adapter.commands().iter().any(|c| c == "continue"));
    assert_eq!(adapter.breakpoint_lines().last(), Some(&vec![2, 4]), "the caret's line joins the file's breakpoints");
    adapter.stops.send(4).unwrap();
    wait(&mut s, "the stop at line 4", |s| at_line(s, 3));
    wait(&mut s, "the breakpoint lifted", |_| adapter.breakpoint_lines().last() == Some(&vec![2]));
    assert_eq!(s.state().breakpoints().all().len(), 1, "the user's breakpoints are unchanged");
    s.dispatch(Command::StopLaunch);
    wait(&mut s, "the end", |s| s.state().debug().is_some_and(|d| *d.debugger.status() == debug_core::Status::Ended));
    s.dispatch(Command::StopLaunch);
    if let Some(p) = s.state().terminal().prompt() { let ticket = p.ticket; s.dispatch(Command::Terminal(T::Confirm { ticket, accept: true })); }
    settle(&mut s, |s| s.disabled(CommandId::StopLaunch).is_some());
}

#[test]
fn a_stop_shows_the_values_each_line_above_it_names() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("app/x.rb", "a = 1\nb = 2\nab = a + b\nputs a\n")], "app/x.rb");
    let file = d.path().join("app/x.rb");
    let tab = s.state().active().unwrap().id();
    assert!(!s.state().has_inline_debug(tab));
    s.debug_stop_for_tests(&file, 3);
    let tab = s.state().active().unwrap().id();
    assert!(s.state().has_inline_debug(tab));
    let values: Vec<Option<String>> = (0..4).map(|l| s.state().inline_debug_values(tab, l)).collect();
    // `a` alone, not inside `ab`; nothing past the stop (line 3, 0-based 2).
    assert_eq!(values, [Some("a = 1".into()), None, Some("a = 1".into()), None]);
}

#[test]
fn remove_watch_removes_the_watch_selected_in_the_debug_view() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("app/x.rb", SCRIPT)], "app/x.rb");
    let file = d.path().join("app/x.rb");
    s.debug_stop_for_tests(&file, 2);
    s.dispatch(Command::Debug(DebugCommand::AddWatch("a * 2".into())));
    s.dispatch(Command::Debug(DebugCommand::AddWatch("b".into())));
    assert_eq!(s.disabled(CommandId::RemoveWatch), Some("Select a watch in the debug view"));
    let row = result_texts(&s).iter().position(|t| t.starts_with("  b = ")).expect("the watch's row");
    s.dispatch(Command::SelectResult(row));
    assert_eq!(s.disabled(CommandId::RemoveWatch), None);
    let crate::actions::CatalogAction::Command(c) = s.action(CommandId::RemoveWatch) else { panic!("no command") };
    s.dispatch(c);
    let watches: Vec<String> = s.state().debug().unwrap().debugger.watches().iter().map(|w| w.expression.clone()).collect();
    assert_eq!(watches, ["a * 2"]);
}
