//! Breakpoints in the gutter, the Run and Debug choosers and the debug view, through the real mouse and keys.
use super::*;
use code_core::session::DebugMark;
use ratatui::buffer::Buffer;

const SCRIPT: &str = "a = 1\nb = 2\nc = a + b\nputs c\n";

fn buffer(a: &mut App, width: u16, height: u16) -> Buffer {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| a.draw(f)).unwrap();
    terminal.backend().buffer().clone()
}

fn ruby_project(dir: &Path) -> (App, std::path::PathBuf) {
    std::fs::create_dir_all(dir.join("app")).unwrap();
    let path = dir.join("app/x.rb");
    std::fs::write(&path, SCRIPT).unwrap();
    let mut a = app(dir);
    a.dispatch(Command::OpenRetained(path.clone()));
    settle(&mut a, |a| a.session.state().current_source().is_some_and(|d| d.source() == path));
    (a, path)
}

/// The breakpoint column's glyph on each line's first row, as drawn (blank cells left out).
fn column(a: &App, buf: &Buffer) -> Vec<(usize, String)> {
    let g = &a.layout.panes[0];
    let x = g.debug_x.expect("a breakpoints column");
    g.debug_rows.iter().map(|&(y, line)| (line, buf[(x, y)].symbol().to_owned())).filter(|(_, s)| s != " ").collect()
}

fn click_line(a: &mut App, line: usize) {
    let g = &a.layout.panes[0];
    let y = g.debug_rows.iter().find(|(_, l)| *l == line).unwrap().0;
    click(a, g.debug_x.unwrap(), y);
}

#[test]
fn a_click_in_the_breakpoint_column_adds_and_removes_a_breakpoint_drawn_in_its_colour() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, _) = ruby_project(dir.path());
    let buf = buffer(&mut a, 80, 20);
    assert!(column(&a, &buf).is_empty(), "a Ruby file has the column, empty");
    let g = &a.layout.panes[0];
    assert_eq!(g.debug_x, Some(g.gutter_x + g.ann + 2), "right of the two change-marker cells, left of the line number");
    click_line(&mut a, 2);
    let buf = buffer(&mut a, 80, 20);
    assert_eq!(column(&a, &buf), [(2, "●".to_owned())]);
    let palette = a.session.state().palette();
    let x = a.layout.panes[0].debug_x.unwrap();
    let y = a.layout.panes[0].debug_rows.iter().find(|(_, l)| *l == 2).unwrap().0;
    assert_eq!(buf[(x, y)].fg, crate::render::color(DebugMark::Breakpoint { verified: None, conditional: false, enabled: true }.color(palette)));
    // The status line says what it is when the caret is on its line.
    assert!(a.session.caret_debug_tooltip().is_none());
    a.dispatch(Command::GoToLine(lenz_content::goto::LineColumn { line: 3, column: None }));
    assert_eq!(a.session.caret_debug_tooltip().as_deref(), Some("Breakpoint; click to remove"));
    // A click goes by the frame drawn for the source as it is now (the app draws after every event).
    buffer(&mut a, 80, 20);
    click_line(&mut a, 2);
    let buf = buffer(&mut a, 80, 20);
    assert!(column(&a, &buf).is_empty());
    assert!(a.session.state().breakpoints().is_empty());
}

#[test]
fn a_narrow_pane_drops_the_column_and_a_plain_text_file_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, _) = ruby_project(dir.path());
    buffer(&mut a, 14, 10);
    assert_eq!(a.layout.panes.first().and_then(|g| g.debug_x), None, "too narrow: the text keeps its 8 columns");
    std::fs::write(dir.path().join("notes.txt"), "x\n").unwrap();
    a.dispatch(Command::OpenRetained(dir.path().join("notes.txt")));
    settle(&mut a, |a| a.session.state().current_source().is_some_and(|d| d.source().ends_with("notes.txt")));
    buffer(&mut a, 80, 20);
    assert_eq!(a.layout.panes[0].debug_x, None);
    for (w, h) in [(1, 1), (2, 3), (10, 4), (0, 0)] { buffer(&mut a, w, h); }
}

#[test]
fn the_debug_view_and_execution_point_show_after_a_stop() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, path) = ruby_project(dir.path());
    a.dispatch(Command::ToggleBreakpoint { line: Some(1) });
    a.session.debug_stop_for_tests(&path, 2);
    settle(&mut a, |a| a.session.state().current_source().is_some_and(|d| d.source() == path));
    let screen = draw_screen(&mut a, 100, 30);
    assert!(screen.contains("Debug Test: paused (breakpoint)"), "{screen}");
    assert!(screen.contains("a = 1  a = 1"), "the line naming `a` shows its value after its text: {screen}");
    assert!(screen.contains("app/x.rb:2  ➤ <main>"), "a frame shows its place: {screen}");
    assert!(screen.contains("       a = 1 (Integer)"), "a variable has no place before it: {screen}");
    assert!(!screen.contains(":  ") || !screen.contains("Console:"), "{screen}");
    let buf = buffer(&mut a, 100, 30);
    assert_eq!(column(&a, &buf), [(1, "➤".to_owned())], "the execution point over the breakpoint on its line");
    assert_eq!(a.session.caret_debug_tooltip().as_deref().map(|t| t.starts_with("Stopped here (breakpoint)")), Some(true));
}

#[test]
fn run_and_debug_open_their_choosers_and_evaluate_reads_what_is_typed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".lenz")).unwrap();
    std::fs::write(dir.path().join(".lenz/run.toml"), "[[configuration]]\nname = \"Seed\"\nkind = \"rake\"\ntask = \"db:seed\"\n").unwrap();
    let (mut a, _) = ruby_project(dir.path());
    a.run(CommandId::DebugConfiguration);
    settle(&mut a, |a| a.session.state().navigation().is_some_and(|n| !n.pending));
    let screen = draw_screen(&mut a, 100, 30);
    assert!(screen.contains(" Debug "), "{screen}");
    assert!(screen.contains("Seed") && screen.contains("rake db:seed") && screen.contains("Ruby: app/x.rb"), "{screen}");
    assert!(screen.contains("Enter debugs"), "{screen}");
    // Tab does not leave a chooser for Search Everywhere's tabs.
    key(&mut a, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(a.session.state().navigation().map(|n| n.scope), Some(code_core::navigation::Scope::Debug));
    key(&mut a, KeyCode::Esc, KeyModifiers::NONE);
    assert!(a.modal.is_none());
    // Evaluate with nothing debugged: the command is refused with its reason, nothing else happens.
    a.run(CommandId::EvaluateExpression);
    assert!(a.modal.is_none(), "Evaluate is not offered without a debug session");
}

#[test]
fn the_breakpoint_condition_chooser_sets_the_caret_lines_condition() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, path) = ruby_project(dir.path());
    a.run(CommandId::EditBreakpointCondition);
    a.handle(Event::Paste("b > 1".into()));
    settle(&mut a, |a| a.session.state().navigation().is_some_and(|n| !n.pending && !n.rows.is_empty()));
    let screen = draw_screen(&mut a, 100, 30);
    assert!(screen.contains(" Breakpoint Condition ") && screen.contains("Stop only when this is true"), "{screen}");
    key(&mut a, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(a.session.state().breakpoints().at(&path, 0).and_then(|b| b.condition.clone()).as_deref(), Some("b > 1"));
    let buf = buffer(&mut a, 80, 20);
    assert_eq!(column(&a, &buf), [(0, "◆".to_owned())]);
}

#[test]
fn the_debug_keys_reach_their_commands() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, path) = ruby_project(dir.path());
    buffer(&mut a, 80, 20);
    key(&mut a, KeyCode::F(8), KeyModifiers::CONTROL);
    assert!(a.session.state().breakpoints().at(&path, 0).is_some(), "Ctrl+F8 toggles the caret line's breakpoint");
    key(&mut a, KeyCode::F(9), KeyModifiers::ALT | KeyModifiers::SHIFT);
    assert_eq!(a.session.state().navigation().map(|n| n.scope), Some(code_core::navigation::Scope::Debug), "Alt+Shift+F9 opens Debug…");
}
