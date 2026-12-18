use super::*;

/// Answers requests as the Ruby debug gem did in the recorded Rails session (docs/research/ruby-debugger-dap.md),
/// one stop at a time.
struct Fake {
    seq: i64,
    /// Every request the debugger sent, by command.
    seen: Vec<String>,
    /// Requests whose answers the test holds back.
    held: Vec<Value>,
    hold: HashSet<&'static str>,
}

impl Fake {
    fn new() -> Self {
        Self { seq: 1000, seen: Vec::new(), held: Vec::new(), hold: HashSet::new() }
    }

    fn reply(&mut self, d: &mut Debugger, request: &Value, success: bool, body: Value) {
        self.seq += 1;
        d.handle(&json!({"seq": self.seq, "type": "response", "request_seq": request["seq"], "command": request["command"], "success": success, "message": if success { "Success" } else { "boom" }, "body": body}));
    }

    fn event(&mut self, d: &mut Debugger, event: &str, body: Value) {
        self.seq += 1;
        d.handle(&json!({"seq": self.seq, "type": "event", "event": event, "body": body}));
    }

    /// Answer everything in the outbox (and what the answers ask next), except held commands.
    fn run(&mut self, d: &mut Debugger) {
        loop {
            let out = d.take_outbox();
            if out.is_empty() { break }
            for r in out {
                let command = r["command"].as_str().unwrap().to_owned();
                self.seen.push(command.clone());
                if self.hold.contains(command.as_str()) { self.held.push(r); continue }
                self.answer(d, &r);
            }
        }
    }

    fn answer(&mut self, d: &mut Debugger, r: &Value) {
        let args = &r["arguments"];
        match r["command"].as_str().unwrap() {
            "initialize" => {
                self.reply(d, r, true, json!({"supportsConfigurationDoneRequest": true, "exceptionBreakpointFilters": [
                    {"filter": "any", "label": "rescue any exception"}, {"filter": "RuntimeError", "label": "rescue RuntimeError"}]}));
                self.event(d, "initialized", Value::Null);
            }
            "setBreakpoints" => {
                let bps: Vec<Value> = args["breakpoints"].as_array().unwrap().iter().enumerate()
                    .map(|(i, b)| json!({"id": i as i64 + 1, "verified": false, "line": b["line"]})).collect();
                self.reply(d, r, true, json!({"breakpoints": bps}));
            }
            "threads" => self.reply(d, r, true, json!({"threads": [{"id": 1, "name": "#1 bin/rails"}, {"id": 6, "name": "#6 puma srv tp 001"}]})),
            "stackTrace" => {
                let start = args["startFrame"].as_u64().unwrap() as i64;
                let frames: Vec<Value> = (start..(start + 3).min(5)).map(|i| json!({"id": 10 + i, "name": format!("frame{i}"), "line": 7 + i,
                    "source": {"path": format!("/app/f{i}.rb")}})).collect();
                self.reply(d, r, true, json!({"stackFrames": frames, "totalFrames": 5}));
            }
            "scopes" => {
                let f = args["frameId"].as_i64().unwrap();
                self.reply(d, r, true, json!({"scopes": [{"name": "Local variables", "variablesReference": f * 100}, {"name": "Global variables", "variablesReference": 9}]}));
            }
            "variables" => {
                let reference = args["variablesReference"].as_i64().unwrap();
                let vars = if reference == 9 { json!([{"name": "$0", "value": "\"bin/rails\"", "type": "String", "variablesReference": 0}]) }
                    else if reference % 100 == 0 { json!([
                        {"name": "%self", "value": "#<PostsController>", "type": "PostsController", "variablesReference": reference + 1},
                        {"name": "count", "value": "1", "type": "Integer", "variablesReference": 0},
                        {"name": "greeting", "value": "nil", "type": "NilClass", "variablesReference": 0}]) }
                    else { json!([{"name": "@_action_name", "value": "\"index\"", "type": "String", "variablesReference": 0}]) };
                self.reply(d, r, true, json!({"variables": vars}));
            }
            "evaluate" => {
                let e = args["expression"].as_str().unwrap();
                if e == "no_such_name" { self.reply(d, r, false, Value::Null) }
                else { self.reply(d, r, true, json!({"result": format!("<{e}>"), "variablesReference": 0})) }
            }
            _ => self.reply(d, r, true, Value::Null),
        }
    }
}

fn started() -> (Debugger, Fake) {
    let mut d = Debugger::new();
    let mut f = Fake::new();
    d.set_breakpoints(Path::new("/app/c.rb"), vec![Spec { line: 7, ..Spec::default() }]);
    f.run(&mut d);
    (d, f)
}

fn stop(d: &mut Debugger, f: &mut Fake) {
    f.event(d, "stopped", json!({"reason": "breakpoint", "threadId": 6, "text": " BP - Line /app/c.rb:7", "allThreadsStopped": true}));
    f.run(d);
}

#[test]
fn the_handshake_configures_breakpoints_and_runs() {
    let (d, f) = started();
    assert_eq!(f.seen, ["initialize", "launch", "setBreakpoints", "setExceptionBreakpoints", "configurationDone"]);
    assert_eq!(*d.status(), Status::Running);
    assert_eq!(d.exception_filters(), [("any".into(), "rescue any exception".into()), ("RuntimeError".into(), "rescue RuntimeError".into())]);
    // Pending until the file loads, as the gem answers a breakpoint in a file not yet required.
    let b = &d.breakpoints(Path::new("/app/c.rb"))[0];
    assert_eq!((b.id, b.verified), (Some(1), Some(false)));
}

#[test]
fn a_breakpoint_event_verifies_a_pending_breakpoint_by_id() {
    let (mut d, mut f) = started();
    let before = d.revision();
    f.event(&mut d, "breakpoint", json!({"reason": "changed", "breakpoint": {"id": 1, "verified": true, "line": 7}}));
    assert_eq!(d.breakpoints(Path::new("/app/c.rb"))[0].verified, Some(true));
    assert!(d.revision() > before);
}

#[test]
fn a_stop_fetches_frames_scopes_and_the_first_scopes_variables_only() {
    let (mut d, mut f) = started();
    f.seen.clear();
    stop(&mut d, &mut f);
    assert_eq!(f.seen, ["threads", "stackTrace", "scopes", "variables"]);
    assert_eq!(*d.status(), Status::Stopped);
    assert_eq!(d.stop().unwrap().reason, "breakpoint");
    assert_eq!(d.stop().unwrap().description.as_deref(), Some("BP - Line /app/c.rb:7"));
    assert_eq!(d.frames().len(), 3);
    assert_eq!(d.more_frames(), 2);
    assert_eq!(d.selected_frame().unwrap().path.as_deref(), Some(Path::new("/app/f0.rb")));
    assert_eq!(d.threads().len(), 2);
    let rows = d.variable_rows();
    let shown: Vec<(u16, &str, Fold)> = rows.iter().map(|r| (r.depth, r.name.as_str(), r.fold)).collect();
    assert_eq!(shown, [(0, "Local variables", Fold::Open), (1, "%self", Fold::Closed), (1, "count", Fold::Leaf), (1, "greeting", Fold::Leaf), (0, "Global variables", Fold::Closed)]);
    assert_eq!(rows[2].value, "1");
    assert_eq!(rows[2].kind.as_deref(), Some("Integer"));
}

#[test]
fn opening_a_node_fetches_its_children_once_and_the_choice_survives_the_next_stop() {
    let (mut d, mut f) = started();
    stop(&mut d, &mut f);
    let key = d.variable_rows()[1].key.clone();
    f.hold.insert("variables");
    d.toggle(&key);
    f.run(&mut d);
    assert_eq!(d.variable_rows()[1].fold, Fold::Loading);
    let held = std::mem::take(&mut f.held);
    assert_eq!(held.len(), 1);
    f.hold.clear();
    f.answer(&mut d, &held[0]);
    let rows = d.variable_rows();
    assert_eq!((rows[1].fold, rows[2].depth, rows[2].name.as_str()), (Fold::Open, 2, "@_action_name"));
    // Resume and stop again: %self stays open and its children are fetched afresh.
    assert!(d.resume());
    f.run(&mut d);
    assert_eq!(*d.status(), Status::Running);
    assert!(d.variable_rows().is_empty());
    f.seen.clear();
    stop(&mut d, &mut f);
    assert_eq!(f.seen.iter().filter(|c| *c == "variables").count(), 2);
    assert_eq!(d.variable_rows()[2].name, "@_action_name");
    // Closing it removes its rows without a request.
    f.seen.clear();
    d.toggle(&key);
    f.run(&mut d);
    assert!(f.seen.is_empty());
    assert_eq!(d.variable_rows().len(), 5);
}

#[test]
fn answers_from_an_earlier_stop_are_dropped() {
    let (mut d, mut f) = started();
    f.hold.insert("stackTrace");
    stop(&mut d, &mut f);
    let old = f.held.pop().unwrap();
    // The user resumes before the frames arrive; the old answer must not show frames while running.
    f.hold.clear();
    assert!(d.resume());
    f.run(&mut d);
    f.answer(&mut d, &old);
    assert!(d.frames().is_empty());
    assert_eq!(*d.status(), Status::Running);
}

#[test]
fn stepping_and_controls_need_a_stop_and_name_the_stopped_thread() {
    let (mut d, mut f) = started();
    assert!(!d.step(Step::Over));
    assert!(!d.resume());
    assert!(d.pause());
    let out = d.take_outbox();
    assert_eq!(out[0]["command"], "pause");
    stop(&mut d, &mut f);
    assert!(!d.pause());
    for (step, command) in [(Step::Over, "next"), (Step::Into, "stepIn"), (Step::Out, "stepOut")] {
        assert!(d.step(step));
        let out = d.take_outbox();
        assert_eq!((out[0]["command"].as_str().unwrap(), out[0]["arguments"]["threadId"].as_i64()), (command, Some(6)));
        assert_eq!(*d.status(), Status::Running);
        stop(&mut d, &mut f);
    }
}

#[test]
fn the_console_shows_input_results_errors_and_program_output_within_its_limit() {
    let (mut d, mut f) = started();
    stop(&mut d, &mut f);
    d.evaluate("count + 1");
    d.evaluate("no_such_name");
    d.evaluate("   ");
    f.event(&mut d, "output", json!({"category": "console", "output": "LOGPOINT count=1\n"}));
    f.event(&mut d, "output", json!({"category": "telemetry", "output": "x"}));
    f.run(&mut d);
    let lines: Vec<(ConsoleKind, &str)> = d.console().map(|l| (l.kind, l.text.as_str())).collect();
    assert_eq!(lines, [(ConsoleKind::Input, "count + 1"), (ConsoleKind::Input, "no_such_name"), (ConsoleKind::Output, "LOGPOINT count=1"),
        (ConsoleKind::Result, "<count + 1>"), (ConsoleKind::Error, "boom")]);
    for i in 0..CONSOLE_LIMIT + 10 { d.note(&format!("{i}")) }
    assert_eq!(d.console().len(), CONSOLE_LIMIT);
    let long = "é".repeat(TEXT_LIMIT);
    d.note(&long);
    let last = d.console().next_back().unwrap();
    assert!(last.text.len() <= TEXT_LIMIT + '…'.len_utf8() && last.text.ends_with('…'));
}

#[test]
fn watches_evaluate_at_each_stop_and_frame() {
    let (mut d, mut f) = started();
    d.add_watch("count");
    d.add_watch("count");
    assert_eq!(d.watches().len(), 1);
    assert_eq!(d.watches()[0].value, None);
    stop(&mut d, &mut f);
    assert_eq!(d.watches()[0].value, Some(Ok("<count>".into())));
    f.seen.clear();
    assert!(d.select_frame(1));
    f.run(&mut d);
    assert_eq!(f.seen, ["scopes", "evaluate", "variables"]);
    assert_eq!(d.selected_frame().unwrap().name, "frame1");
    assert_eq!(d.variable_rows()[0].name, "Local variables");
    d.remove_watch(0);
    assert!(d.watches().is_empty());
    assert!(d.resume());
    assert!(!d.select_frame(0));
}

#[test]
fn more_frames_load_after_the_first_page() {
    let (mut d, mut f) = started();
    stop(&mut d, &mut f);
    d.load_more_frames();
    f.run(&mut d);
    assert_eq!(d.frames().len(), 5);
    assert_eq!(d.more_frames(), 0);
    d.load_more_frames();
    assert!(d.take_outbox().is_empty());
}

#[test]
fn breakpoints_set_before_the_handshake_wait_and_later_changes_go_at_once() {
    let mut d = Debugger::new();
    d.set_breakpoints(Path::new("/a.rb"), vec![Spec { line: 3, condition: Some("x > 1".into()), ..Spec::default() }]);
    let out = d.take_outbox();
    assert_eq!(out.len(), 1, "only initialize before the adapter is ready");
    let mut f = Fake::new();
    for r in out { f.answer(&mut d, &r) }
    f.run(&mut d);
    d.set_breakpoints(Path::new("/a.rb"), vec![Spec { line: 4, log_message: Some("x={x}".into()), ..Spec::default() }]);
    let out = d.take_outbox();
    assert_eq!(out[0]["arguments"]["breakpoints"], json!([{"line": 4, "logMessage": "x={x}"}]));
    // The same list again sends nothing.
    d.set_breakpoints(Path::new("/a.rb"), vec![Spec { line: 4, log_message: Some("x={x}".into()), ..Spec::default() }]);
    assert!(d.take_outbox().is_empty());
}

#[test]
fn an_answer_to_an_older_breakpoint_list_is_not_applied_to_the_newer_one() {
    let (mut d, mut f) = started();
    f.hold.insert("setBreakpoints");
    d.set_breakpoints(Path::new("/app/c.rb"), vec![Spec { line: 8, ..Spec::default() }]);
    f.run(&mut d);
    let old = f.held.pop().unwrap();
    d.set_breakpoints(Path::new("/app/c.rb"), vec![Spec { line: 9, ..Spec::default() }]);
    f.run(&mut d);
    f.answer(&mut d, &old);
    let b = &d.breakpoints(Path::new("/app/c.rb"))[0];
    assert_eq!((b.spec.line, b.verified), (9, None));
}

#[test]
fn termination_and_a_closed_connection_end_the_session() {
    let (mut d, mut f) = started();
    stop(&mut d, &mut f);
    f.event(&mut d, "exited", json!({"exitCode": 3}));
    f.event(&mut d, "terminated", Value::Null);
    assert_eq!(*d.status(), Status::Ended);
    assert_eq!(d.exit_code(), Some(3));
    assert!(d.frames().is_empty() && d.stop().is_none());
    d.disconnect(true);
    assert!(d.take_outbox().is_empty());
    let (mut d, _) = started();
    d.disconnect(true);
    assert_eq!(d.take_outbox()[0]["arguments"]["terminateDebuggee"], true);
    d.closed();
    assert_eq!(*d.status(), Status::Ended);
}

#[test]
fn attaching_sends_attach_that_goes_on_running() {
    let mut d = Debugger::attach();
    let mut f = Fake::new();
    f.run(&mut d);
    assert_eq!(f.seen[..2], ["initialize".to_owned(), "attach".to_owned()]);
    assert!(d.attached());
    assert_eq!(*d.status(), Status::Running);
}

#[test]
fn a_refused_handshake_is_said_in_the_console() {
    let mut d = Debugger::new();
    let mut f = Fake::new();
    let out = d.take_outbox();
    f.reply(&mut d, &out[0], false, Value::Null);
    assert_eq!(d.console().next_back().unwrap().text, "initialize failed: boom");
    assert!(d.take_outbox().is_empty());
}
