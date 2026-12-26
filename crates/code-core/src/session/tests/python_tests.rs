//! Python's programs and tests run from the editor: which Python and which command each button starts, and what of it the
//! marks show.

use super::*;
use super::run_debug::wait;
use crate::session::DialogCommand;

/// An environment in `dir` whose Python notes its folder and arguments in `ran`, writes what the file `out` holds as the
/// run's report and goes on while there is a file `wait`.
pub(super) fn venv(root: &Path, dir: &str) {
    use std::os::unix::fs::PermissionsExt;
    let bin = root.join(dir).join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(root.join(dir).join("lib/python3.14/site-packages")).unwrap();
    std::fs::write(root.join(dir).join("pyvenv.cfg"), "version = 3.14.0\n").unwrap();
    std::fs::write(bin.join("python"), format!("#!/bin/sh\necho \"${{PWD##*/}}\" >> '{0}/ran'\nfor a in \"$@\"; do echo \"$a\" >> '{0}/ran'; done\n[ ! -e '{0}/out' ] || cat '{0}/out' > \"$LENZ_TEST_REPORT\"\necho .\n[ ! -e '{0}/wait' ] || sleep 60\n", root.display())).unwrap();
    std::fs::set_permissions(bin.join("python"), std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_python_script_runs_with_its_projects_environment() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    venv(&root, "api/.venv");
    let mut s = project_with(&root, &[("api/pyproject.toml", "[project]\nname = \"api\"\n"), ("api/seed.py", "print(1)\n")], "api/seed.py");
    s.dispatch(Command::LaunchFile { debug: false });
    assert!(s.state().messages.iter().any(|m| m.contains("Python: api/seed.py (Python: api/.venv/bin/python)")), "{:?}", s.state().messages);
    wait(&mut s, "the script", |s| s.state().terminal().active().is_some_and(|t| t.exit().is_some()));
    assert_eq!(std::fs::read_to_string(root.join("ran")).unwrap(), "api\nseed.py\n");
    // A configured environment that is gone is said, and nothing else runs.
    std::fs::write(root.join("api/pyproject.toml"), "[tool.pyright]\nvenvPath = \".\"\nvenv = \"gone\"\n").unwrap();
    let tabs = s.state().terminal().tabs().len();
    s.dispatch(Command::LaunchFile { debug: false });
    let said = s.state().messages.last().unwrap();
    assert!(said.contains("api/gone does not exist") && said.contains("python3 -m venv") && !said.contains("Pyright"), "{said}");
    assert_eq!(s.state().terminal().tabs().len(), tabs);
}

#[test]
fn a_form_says_that_a_script_or_a_module_is_needed() {
    let d = tempfile::tempdir().unwrap();
    let mut s = project_with(d.path(), &[("x.py", "def x(): pass\n")], "x.py");
    s.dispatch(Command::RunDialog(DialogCommand::Open(None)));
    s.dispatch(Command::RunDialog(DialogCommand::Add { kind: &crate::run_config::python::PYTHON, folder: None }));
    let error = |s: &Session, id: &str| s.state().run_dialog().unwrap().fields().into_iter().find(|f| f.id == id).unwrap().error;
    let set = |s: &mut Session, id: &'static str, text: &str| { s.dispatch(Command::RunDialog(DialogCommand::SetField(id, text.into()))); };
    assert_eq!((error(&s, "script"), error(&s, "module")), (Some("It needs a script or a module"), None));
    set(&mut s, "module", "shop.worker");
    assert_eq!(error(&s, "script"), None);
    set(&mut s, "script", "x.py");
    assert_eq!(error(&s, "script"), Some("Give a script or a module, not both"));
    set(&mut s, "module", "");
    assert_eq!((error(&s, "script"), error(&s, "module")), (None, None));
}

const CART_TEST: &str = "import pytest

@pytest.mark.parametrize(\"n\", [1, 2])
def test_prices(n):
    pass

class TestCart:
    def test_total(self):
        pass

    def test_tax(self):
        pass
";

/// A project in the folder `api` with its own environment ([`venv`]), whose tests are open.
pub(super) fn python_project(root: &Path, more: &[(&str, &str)]) -> Session {
    venv(root, "api/.venv");
    let mut files = vec![("x.rb", "x = 1\n"), (".gitignore", ".venv\n"), ("api/pyproject.toml", "[project]\nname = \"api\"\n"), ("api/shop/cart.py", "def test_not(): pass\n"),
        ("api/tests/requirements.txt", "pytest\n"), ("api/tests/shop/test_cart.py", CART_TEST), ("api/tests/test_tax.py", "def test_rate(): pass\n")];
    files.extend(more);
    let mut s = project_with(root, &files, "x.rb");
    open(&mut s, &root.join("api/tests/shop/test_cart.py"));
    s
}

fn open(s: &mut Session, path: &Path) {
    s.dispatch(Command::Open(path.to_owned()));
    settle(s, |s| s.state().current_source().is_some_and(|d| d.source() == path) && s.state.active().is_some_and(|t| t.highlights.is_some()));
}

/// The folder and arguments of what `command` started.
fn ran(s: &mut Session, root: &Path, command: Command) -> Vec<String> {
    let _ = std::fs::remove_file(root.join("ran"));
    s.dispatch(command);
    settle(s, |s| !s.state().test_results().running());
    std::fs::read_to_string(root.join("ran")).unwrap_or_default().lines().map(str::to_owned).collect()
}

fn pytest(args: &[&str]) -> Vec<String> {
    ["api", "-m", "pytest"].iter().chain(args).map(|a| (*a).to_owned()).collect()
}

fn explorer(s: &mut Session, path: &str) {
    s.dispatch(Command::SetExplorer(crate::workspace::Explorer { visible: true, selected: Some(path.into()), top: None }));
}

fn labels(s: &Session) -> Vec<String> {
    s.state().terminal().view(crate::terminal::Panel::Run).tabs().map(|t| t.label().to_owned()).collect()
}

#[test]
fn run_buttons_run_python_tests() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let mut s = python_project(&root, &[]);
    let run = |s: &mut Session, scope| ran(s, &root, Command::RunTests(scope));
    assert_eq!(run(&mut s, RunScope::Line(3)), pytest(&["tests/shop/test_cart.py::test_prices"]));
    assert_eq!(run(&mut s, RunScope::Line(7)), pytest(&["tests/shop/test_cart.py::TestCart::test_total"]));
    assert_eq!(labels(&s), ["pytest: TestCart::test_total"]);
    assert_eq!(run(&mut s, RunScope::Line(6)), pytest(&["tests/shop/test_cart.py::TestCart"]));
    assert_eq!(run(&mut s, RunScope::File), pytest(&["tests/shop/test_cart.py"]));
    assert_eq!(labels(&s), ["pytest: tests/shop/test_cart.py"]);
    explorer(&mut s, "api/tests");
    assert_eq!(run(&mut s, RunScope::Explorer), pytest(&["tests/test_tax.py", "tests/shop/test_cart.py"]));
    assert_eq!(labels(&s), ["pytest: api/tests (2 files)"]);
}

#[test]
fn a_python_source_file_runs_its_test() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let mut s = python_project(&root, &[]);
    open(&mut s, &root.join("api/shop/cart.py"));
    assert!(s.state().tests().is_none(), "an ordinary Python file pays for no search of tests");
    assert_eq!(ran(&mut s, &root, Command::RunTests(RunScope::File)), pytest(&["tests/shop/test_cart.py"]));
}

#[test]
fn a_pytest_configuration_marks_what_it_covers() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let entry = |name: &str, path: &str| format!("[[configuration]]\nname = \"{name}\"\nkind = \"pytest\"\n{path}cwd = \"api\"\n");
    let text = [("all", ""), ("folder", "path = \"tests/shop\"\n"), ("file", "path = \"tests/test_tax.py\"\n"), ("one", "path = \"tests/shop/test_cart.py\"\ntest = \"TestCart::test_tax\"\n")].map(|(n, p)| entry(n, p)).concat();
    let mut s = python_project(&root, &[(crate::run_config::FILE, &text)]);
    let shown = |s: &Session| {
        let tab = s.state().active().unwrap().id();
        s.state().test_controls(tab, 0..100).iter().filter(|c| c.mark.glyph() == '●').count()
    };
    for (name, cart, tax) in [("all", 4, 1), ("folder", 4, 0), ("file", 0, 1), ("one", 2, 0)] {
        for (file, running) in [("api/tests/shop/test_cart.py", cart), ("api/tests/test_tax.py", tax)] {
            open(&mut s, &root.join(file));
            s.dispatch(Command::Launch { name: name.into(), debug: false });
            assert_eq!(shown(&s), running, "{name} {file} {:?}", s.state().messages);
            settle(&mut s, |s| !s.state().test_results().running());
        }
    }
}

#[test]
fn three_languages_run_their_tests_in_turn() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    for (tool, name) in [("bin/rspec", "rspec"), ("tools/go", "go")] {
        std::fs::create_dir_all(root.join(tool).parent().unwrap()).unwrap();
        std::fs::write(root.join(tool), format!("#!/bin/sh\necho {name} >> '{}/ran'\n", root.display())).unwrap();
        std::fs::set_permissions(root.join(tool), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut s = python_project(&root, &[("Gemfile", "\n"), ("spec/a_spec.rb", "describe 'a' do\n  it 'b' do; end\nend\n"), ("go/go.mod", "module x\n"), ("go/x_test.go", "package x\n\nfunc TestX(t *testing.T) {}\n")]);
    test_runs::provider_env(&mut s, &root, "gopls", serde_json::json!({"PATH": format!("{}:{}", root.join("tools").display(), std::env::var("PATH").unwrap_or_default())}));
    explorer(&mut s, "");
    let mut lines = ran(&mut s, &root, Command::RunTests(RunScope::Explorer));
    lines.retain(|l| ["rspec", "go", "pytest"].contains(&l.as_str()));
    lines.sort();
    assert_eq!(lines, ["go", "pytest", "rspec"]);
    let mut shown = labels(&s);
    shown.sort();
    assert_eq!(shown, ["RSpec: . (1 file)", "go test: go (1 file)", "pytest: api (2 files)"]);
}

fn marks(s: &Session) -> Vec<(usize, char)> {
    let tab = s.state().active().unwrap().id();
    s.state().test_controls(tab, 0..100).iter().map(|c| (c.line, c.mark.glyph())).collect()
}

/// What the plugin writes of a test in `tests/shop/test_cart.py`: that it begins, and how it ended.
fn begins(name: &str) -> String {
    format!("{{\"event\":\"begin\",\"file\":\"tests/shop/test_cart.py\",\"line\":3,\"name\":\"{name}\"}}\n")
}

fn ends(name: &str, more: &str) -> String {
    format!("{}{{\"event\":\"example\",\"file\":\"tests/shop/test_cart.py\",\"line\":3,\"name\":\"{name}\",{more}}}\n", begins(name))
}

#[test]
fn python_results_mark_their_tests_and_lead_to_the_failure() {
    let d = tempfile::tempdir().unwrap();
    // Opened through a link, whose real name Python uses.
    std::fs::create_dir(d.path().join("real")).unwrap();
    std::os::unix::fs::symlink(d.path().join("real"), d.path().join("opened")).unwrap();
    let root = d.path().join("opened");
    let mut s = python_project(&root, &[]);
    let failed = "\"status\":\"failed\",\"message\":\"assert [1, 2] == [1, 3]\",\"kind\":\"text\",\"expected\":\"[1, 3]\",\"actual\":\"[1, 2]\",\"backtrace\":[{\"file\":\"tests/shop/test_cart.py\",\"line\":5,\"label\":\"test_prices\"}]";
    std::fs::write(root.join("out"), [ends("test_prices[1]", "\"status\":\"passed\""), ends("test_prices[2]", failed), ends("TestCart::test_total", "\"status\":\"passed\""), ends("TestCart::test_tax", "\"status\":\"skipped\"")].concat()).unwrap();
    ran(&mut s, &root, Command::RunTests(RunScope::File));
    assert_eq!(marks(&s), [(3, '✗'), (6, '○'), (7, '✓'), (10, '○')]);
    assert!(s.state().messages.iter().any(|m| m == "pytest: tests/shop/test_cart.py: 2 passed, 1 failed, 1 skipped"), "{:?}", s.state().messages);
    s.dispatch(Command::StepTestFailure { forward: true });
    assert_eq!(s.caret_line(s.state().active().unwrap()), Some(4));
    assert_eq!(s.disabled(CommandId::ShowTestDifference), None);
    assert_eq!(ran(&mut s, &root, Command::RerunTests { failed: true }), pytest(&["tests/shop/test_cart.py::test_prices[2]"]));
    // The plugin is given beside what the run has already.
    let env = &s.state().terminal().view(crate::terminal::Panel::Run).active().unwrap().program().unwrap().env;
    let given = |name: &str| env.iter().rev().find(|(k, _)| k == name).unwrap().1.to_string_lossy().into_owned();
    assert!(std::path::Path::new(given("PYTHONPATH").split(':').next().unwrap()).join("lenz_pytest.py").is_file());
    assert_eq!(given("PYTEST_PLUGINS"), "lenz_pytest");
}

#[test]
fn a_test_that_never_ends_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let mut s = python_project(&root, &[]);
    std::fs::write(root.join("out"), ends("TestCart::test_total", "\"status\":\"passed\"") + &begins("TestCart::test_tax")).unwrap();
    ran(&mut s, &root, Command::RunTests(RunScope::File));
    let shown = |s: &Session| s.state().test_results().failures().map(|(f, e)| (f.strip_prefix(&root).unwrap().to_string_lossy().into_owned(), e.name.clone(), e.message.clone())).collect::<Vec<_>>();
    let unfinished = [("api/tests/shop/test_cart.py".to_owned(), "TestCart::test_tax".to_owned(), Some("It did not finish".to_owned()))];
    assert_eq!(shown(&s), unfinished);
    assert_eq!(marks(&s), [(3, '▶'), (6, '✗'), (7, '✓'), (10, '✗')]);
    assert!(s.state().messages.iter().any(|m| m.ends_with("1 passed, 1 failed")), "{:?}", s.state().messages);
    // So is the one that runs when the run is stopped.
    std::fs::write(root.join("wait"), "").unwrap();
    s.dispatch(Command::RunTests(RunScope::File));
    settle(&mut s, |s| s.state().test_results().entries(&root.join("api/tests/shop/test_cart.py")).iter().any(|e| e.name == "TestCart::test_total"));
    assert_eq!(shown(&s), []);
    s.dispatch(Command::StopTestRun);
    settle(&mut s, |s| !s.state().test_results().running());
    assert_eq!(shown(&s), unfinished);
}

#[test]
fn a_python_that_reads_no_environment_runs_without_results() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().canonicalize().unwrap();
    let mut s = python_project(&root, &[(crate::run_config::FILE, "[[configuration]]\nname = \"all\"\nkind = \"pytest\"\ncwd = \"api\"\npython_args = [\"-bE\"]\n")]);
    assert_eq!(ran(&mut s, &root, Command::Launch { name: "all".into(), debug: false })[..3], ["api", "-bE", "-m"]);
    assert!(s.state().messages.iter().any(|m| m.starts_with("Results and Show Difference are unavailable: Python's -E")), "{:?}", s.state().messages);
}

#[test]
fn create_test_makes_a_python_test_and_opens_it() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("proj");
    let mut s = project_with(&root, &[("pyproject.toml", "[project]\nname = \"shop\"\n"), ("tests/test_a.py", "def test_a(): pass\n"), ("tests/base.py", "x = 1\n"), ("shop/cart.py", "def total(): pass\n")], "shop/cart.py");
    assert_eq!(s.disabled(CommandId::CreateTest), None);
    for bad in ["tests/cart.py", "tests/tests.py", "tests/test_cart.rb", "test_shop/cart.py"] { assert_eq!(s.create_test_refusal(bad).as_deref(), Some("A Python test's name is test_….py or …_test.py"), "{bad}") }
    assert_eq!(s.create_test_refusal("tests/cart_test.py"), None);
    s.dispatch(Command::CreateTest);
    let made = root.join("tests/test_cart.py");
    assert_eq!(std::fs::read_to_string(&made).unwrap(), "from shop import cart\n\n\ndef test_cart():\n    pass\n");
    settle(&mut s, |s| s.state().current_source().is_some_and(|d| d.source() == made));
    settle(&mut s, |s| s.state().selection().is_some());
    assert_eq!(s.caret_line(s.state().active().unwrap()), Some(3));
    assert_eq!(s.disabled(CommandId::CreateTest), Some("This file is a test"));
    s.dispatch(Command::GoToTest);
    settle(&mut s, |s| s.state().current_source().is_some_and(|d| d.source() == root.join("shop/cart.py")) && s.state().project().unwrap().paths().iter().any(|p| **p == *"tests/test_cart.py"));
    s.dispatch(Command::CreateTest);
    assert!(s.state().notices().iter().any(|m| m.contains("already has a test, tests/test_cart.py")), "{:?}", s.state().notices());
}
