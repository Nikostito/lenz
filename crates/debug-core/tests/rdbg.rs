//! The client against Ruby's real debug gem. Opt-in: `LENZ_RDBG_TESTS=1 cargo test -p debug-core --test rdbg`, with
//! `rdbg` on PATH (the `debug` gem, Ruby 2.7 or later). Without it the test says so and passes.
#![cfg(unix)]

use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

use debug_core::{Connection, ConsoleKind, Debugger, Fold, Incoming, Spec, Status, Step};

const SCRIPT: &str = "def add(a, b)\n  sum = a + b\n  sum\nend\nx = add(1, 2)\nputs \"x=#{x}\"\n";

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Driver {
    d: Debugger,
    c: Connection,
    rx: mpsc::Receiver<Incoming>,
    closed: bool,
}

impl Driver {
    fn flush(&mut self) {
        for m in self.d.take_outbox() {
            let _ = self.c.send(&m);
        }
    }

    /// Feed messages until `done` holds; panics after ten seconds.
    fn until(&mut self, what: &str, done: impl Fn(&Debugger) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        self.flush();
        while !done(&self.d) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(Incoming::Message(m)) => self.d.handle(&m),
                Ok(Incoming::Closed { .. }) => { self.closed = true; self.d.closed() }
                Err(_) => panic!("timed out waiting for {what}; console: {:?}", self.d.console().collect::<Vec<_>>()),
            }
            self.flush();
        }
    }
}

#[test]
fn a_breakpoint_stops_a_ruby_script_and_its_state_can_be_read_and_stepped() {
    if std::env::var_os("LENZ_RDBG_TESTS").is_none() {
        eprintln!("skipped: set LENZ_RDBG_TESTS=1 with rdbg on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("add.rb");
    std::fs::write(&script, SCRIPT).unwrap();
    let sock = dir.path().join("dap.sock");
    let _program = Program(Command::new("rdbg").arg("--open").arg(format!("--sock-path={}", sock.display())).arg("-c").arg("--")
        .arg("ruby").arg(&script).current_dir(dir.path()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("rdbg on PATH"));
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    // As soon as the socket accepts: the reader tolerates the gem's console lines before the first frame.
    let c = Connection::connect(&sock, Duration::from_secs(20), &AtomicBool::new(false), move |m| { let _ = tx.send(m); }).unwrap();
    let mut d = Debugger::new();
    d.set_breakpoints(&script, vec![Spec { line: 2, ..Spec::default() }]);
    let mut run = Driver { d, c, rx, closed: false };

    run.until("the stop at line 2", |d| d.selected_frame().is_some() && d.variable_rows().iter().any(|r| r.name == "a"));
    eprintln!("stopped {:?} after launch", started.elapsed());
    let top = run.d.selected_frame().unwrap().clone();
    assert_eq!((top.line, top.path.as_deref()), (2, Some(script.as_path())));
    assert_eq!(run.d.stop().unwrap().reason, "breakpoint");
    let rows = run.d.variable_rows();
    // The gem lets any object be opened, an Integer too (its `#class`).
    let value = |name: &str| rows.iter().find(|r| r.name == name).map(|r| (r.value.clone(), r.kind.clone(), r.fold));
    assert_eq!(value("a"), Some(("1".into(), Some("Integer".into()), Fold::Closed)));
    assert_eq!(value("b"), Some(("2".into(), Some("Integer".into()), Fold::Closed)));
    assert_eq!(run.d.breakpoints(&script)[0].verified, Some(true));

    run.d.evaluate("a + b");
    run.until("the evaluation", |d| d.console().any(|l| l.kind == ConsoleKind::Result));
    assert_eq!(run.d.console().find(|l| l.kind == ConsoleKind::Result).unwrap().text, "3");

    run.d.add_watch("a * 10");
    run.until("the watch", |d| d.watches()[0].value.is_some());
    assert_eq!(run.d.watches()[0].value, Some(Ok("10".into())));

    assert!(run.d.step(Step::Over));
    // Frames arrive first; the variables follow from their scopes.
    run.until("the step to line 3 and its variables", |d| d.selected_frame().is_some_and(|f| f.line == 3) && d.variable_rows().iter().any(|r| r.name == "sum"));
    assert!(run.d.variable_rows().iter().any(|r| r.name == "sum" && r.value == "3"));

    assert!(run.d.step(Step::Out));
    run.until("the step out", |d| *d.status() == Status::Stopped && d.selected_frame().is_some());
    assert!(run.d.frames().iter().any(|f| f.path.as_deref() == Some(Path::new(&script))));

    assert!(run.d.resume());
    run.until("the program's end", |d| *d.status() == Status::Ended);
    assert!(run.closed || *run.d.status() == Status::Ended);
}
