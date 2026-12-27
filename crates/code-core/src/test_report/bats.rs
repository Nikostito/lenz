//! Tests of `lenz_bats.sh`, Bats' formatter: with what Bats 1.13 wrote to one, and with the installed Bats.

use std::{io::Write, path::Path, process::{Command, Stdio}};

use super::*;

const CART: &str = r#"#!/usr/bin/env bats
@test "adds two prices" {
  true
}
@test "costs $5 \ \"more\"" {
  false
}
@test "is skipped" { skip "not now"; }
@test 'compares' {
  assert_equal b a
}
"#;

/// What `text`, a stream of Bats' results of the file `test/cart.bats` in `root`, becomes.
fn read(root: &Path, text: &str) -> Vec<Event> {
    std::fs::create_dir_all(root.join("test")).unwrap();
    std::fs::write(root.join("test/cart.bats"), CART).unwrap();
    let file = root.join("report.jsonl");
    let _ = std::fs::remove_file(&file);
    let mut bash = Command::new("bash").arg("-c").arg(BATS.1).current_dir(root).env("LENZ_TEST_REPORT", &file).env_remove("BATS_CWD").stdin(Stdio::piped()).spawn().unwrap();
    bash.stdin.take().unwrap().write_all(text.replace("ROOT", root.to_str().unwrap()).as_bytes()).unwrap();
    assert!(bash.wait().unwrap().success());
    let mut reader = Reader::new(file);
    let events = reader.poll().unwrap();
    assert_eq!(reader.malformed(), 0);
    events
}

fn examples(events: Vec<Event>) -> Vec<Example> {
    events.into_iter().filter_map(|e| match e { Event::Example(e) => Some(e), _ => None }).collect()
}

#[test]
fn bats_stream_becomes_results_with_their_places() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let events = read(&root, "1..5\nsuite ROOT/test/cart.bats\nbegin 1 adds two prices\nok 1 adds two prices in 12ms\nbegin 2 costs --tags more\nnot ok 2 costs --tags more\n# (from function `pay' in file bin/cart.sh, line 3,\n#  in test file test/cart.bats, line 6)\n#   `false' failed\n\
        # \u{1b}[1mloud\u{1b}[0m\t\"x\" \\\n#\n# ok 9 not a result\nbegin 3 is skipped\nok 3 is skipped # skip not now\nbegin 4 compares\nnot ok 4 compares\n# -- values do not equal --\n# expected : b\n# actual   : a\n# --\nsuite ROOT/test/cart.bats\nnot ok 5 setup_file failed\n# (from function `setup_file' in test file test/cart.bats, line 1)\n#   `false' failed\n");
    assert_eq!(events.first(), Some(&Event::Start { framework: "bats".into() }));
    assert_eq!(events.last(), Some(&Event::Finish { examples: 5, failures: 3 }));
    let file = root.join("test/cart.bats");
    assert!(events.contains(&Event::Begin { file: file.clone(), line: 5, name: r#"costs $5 \ \"more\""#.into() }), "{events:?}");
    let all = examples(events);
    assert!(all.iter().all(|e| e.file == file && e.duration < 60.0));
    assert_eq!(all.iter().map(|e| (e.name.as_str(), e.line, e.status, e.extent)).collect::<Vec<_>>(), [
        ("adds two prices", 2, Status::Passed, Extent::Test), (r#"costs $5 \ \"more\""#, 5, Status::Failed, Extent::Test), ("is skipped", 8, Status::Skipped, Extent::Test),
        ("compares", 9, Status::Failed, Extent::Test), ("cart.bats: setup_file failed", 1, Status::Error, Extent::Package)]);
    assert_eq!(all.iter().map(|e| e.message.as_deref()).collect::<Vec<_>>(), [None, Some("`false' failed\n\u{1b}[1mloud\u{1b}[0m\t\"x\" \\\n\nok 9 not a result"), Some("not now"), Some("-- values do not equal --\nexpected : b\nactual   : a\n--"), Some("`false' failed")]);
    let frame = |file: &str, line, label: &str| Frame { file: root.join(file), line, label: label.into() };
    assert_eq!(all[1].backtrace, [frame("bin/cart.sh", 3, "pay"), frame("test/cart.bats", 6, "")]);
    assert_eq!((all[3].expected.as_deref(), all[3].actual.as_deref(), all[3].kind), (Some("b"), Some("a"), Some(ValueKind::Text)));
    // One that never ended has only begun, and nothing at all is a run without results.
    let cut = read(&root, "1..1\nsuite ROOT/test/cart.bats\nbegin 1 adds two prices\n");
    assert!(matches!(cut.as_slice(), [Event::Start { .. }, Event::Begin { .. }, Event::Finish { examples: 0, failures: 0 }]), "{cut:?}");
    assert_eq!(read(&root, "").len(), 2);
}
