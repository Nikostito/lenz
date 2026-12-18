//! Breakpoints in the gutter, the debug view after a stop, and the Run and Debug choosers, through real clicks and
//! keys.
use super::*;

const SCRIPT: &str = "a = 1\nb = 2\nc = a + b\nputs c\n";

/// A trusted project with a Ruby file open, and a Run Configuration file.
fn ruby_project(cx: &mut TestAppContext) -> (Fixture, PathBuf) {
    let f = fixture(cx, None);
    let root = f.dir.path().join("proj");
    std::fs::create_dir_all(root.join("app")).unwrap();
    std::fs::create_dir_all(root.join(".lenz")).unwrap();
    let root = std::fs::canonicalize(&root).unwrap();
    std::fs::write(root.join("app/x.rb"), SCRIPT).unwrap();
    std::fs::write(root.join("notes.txt"), "x\n").unwrap();
    std::fs::write(root.join(".lenz/run.toml"), "[[configuration]]\nname = \"Seed\"\nkind = \"rake\"\ntask = \"db:seed\"\n").unwrap();
    f.view.update(cx, |v, cx| v.open_root(root.clone(), cx));
    settle(cx, &f, scanned);
    f.view.update(cx, |v, cx| v.open(root.join("app/x.rb"), cx));
    settle(cx, &f, active_is("app/x.rb"));
    (f, root)
}

fn painted(v: &mut VisualTestContext, f: &Fixture) -> Vec<(u8, usize, char)> {
    f.view.read_with(v, |r, _| r.debug_marks_painted().iter().map(|&(pane, line, glyph, _)| (pane, line, glyph)).collect())
}

fn click_column(v: &mut VisualTestContext, f: &Fixture, row: usize) {
    let (x, y) = f.view.read_with(v, |r, _| r.debug_column_point(0, row)).expect("a breakpoints column");
    v.simulate_click(point(px(x), px(y)), Modifiers::default());
}

#[gpui::test]
fn gui_a_click_in_the_breakpoint_column_adds_and_removes_a_breakpoint(cx: &mut TestAppContext) {
    let (f, root) = ruby_project(cx);
    let mut v = visual(cx, &f);
    v.simulate_resize(size(px(900.0), px(500.0)));
    draw(&mut v);
    let g = f.view.read_with(&v, |r, _| r.panes[0]);
    assert_eq!((g.dbg, g.run), (run_w(), 0.0), "a Ruby file has the column; no tests, no run column");
    assert!(painted(&mut v, &f).is_empty());
    click_column(&mut v, &f, 2);
    draw(&mut v);
    assert_eq!(painted(&mut v, &f), [(0, 2, '●')]);
    let (color, error) = f.view.read_with(&v, |r, _| (r.debug_marks_painted()[0].3, r.session().state().palette().error));
    assert_eq!(color, error);
    assert!(f.view.read_with(&v, |r, _| r.session().state().breakpoints().at(&root.join("app/x.rb"), 2).is_some()));
    click_column(&mut v, &f, 2);
    draw(&mut v);
    assert!(painted(&mut v, &f).is_empty());
    // A text file has no column, so its text keeps its place.
    f.view.update(&mut v, |r, cx| r.open(root.join("notes.txt"), cx));
    settle(cx, &f, active_is("notes.txt"));
    let mut v = visual(cx, &f);
    draw(&mut v);
    assert_eq!(f.view.read_with(&v, |r, _| r.panes[0].dbg), 0.0);
}

#[gpui::test]
fn gui_the_column_gives_way_in_a_narrow_window(cx: &mut TestAppContext) {
    let (f, _) = ruby_project(cx);
    let mut v = visual(cx, &f);
    for (w, h) in [(900.0, 500.0), (120.0, 200.0), (60.0, 80.0), (1.0, 1.0)] {
        v.simulate_resize(size(px(w), px(h)));
        draw(&mut v);
        let g = f.view.read_with(&v, |r, _| r.panes.first().copied());
        if let Some(g) = g { assert!(g.dbg == 0.0 || f32::from(g.text.size.width) >= 40.0, "{w}x{h}: {g:?}"); }
    }
}

#[gpui::test]
fn gui_a_stop_shows_the_execution_point_and_the_debug_view(cx: &mut TestAppContext) {
    let (f, root) = ruby_project(cx);
    let mut v = visual(cx, &f);
    v.simulate_resize(size(px(1000.0), px(700.0)));
    let path = root.join("app/x.rb");
    f.view.update(&mut v, |r, cx| r.dispatch(Command::ToggleBreakpoint { line: Some(1) }, cx));
    f.view.update(&mut v, |r, cx| { r.session_mut_for_tests().debug_stop_for_tests(&path, 2); cx.notify(); });
    draw(&mut v);
    assert_eq!(painted(&mut v, &f), [(0, 1, '➤')], "the execution point over the breakpoint on its line");
    let inline = f.view.read_with(&v, |r, _| r.inline_problem_labels());
    assert!(inline.iter().any(|(line, text, _)| *line == 0 && text == "a = 1"), "the line naming `a` shows its value: {inline:?}");
    let labels = f.view.update(&mut v, |r, _| r.panel_contents(30, 0).0.into_iter().map(|r| r.label).collect::<Vec<_>>());
    assert!(labels.iter().any(|l| l == "app/x.rb:2: ➤ <main>"), "a frame shows its place: {labels:?}");
    assert!(labels.iter().any(|l| l == "      a = 1 (Integer)"), "a variable has none: {labels:?}");
    assert!(labels.iter().any(|l| l == "Console"), "{labels:?}");
    // Enter on the frame row opens its line; a dialog keeps a click in the column.
    v.simulate_keystrokes("ctrl-shift-a");
    draw(&mut v);
    assert!(f.view.read_with(&v, |r, _| r.modal.is_some()));
    click_column(&mut v, &f, 3);
    assert!(f.view.read_with(&v, |r, _| r.session().state().breakpoints().at(&path, 3).is_none()), "the dialog took the click");
}

#[gpui::test]
fn gui_run_and_debug_choose_from_their_own_lists(cx: &mut TestAppContext) {
    let (f, _) = ruby_project(cx);
    let mut v = visual(cx, &f);
    v.simulate_resize(size(px(900.0), px(500.0)));
    v.simulate_keystrokes("alt-shift-f9");
    settle(cx, &f, |r| r.session().state().navigation().is_some_and(|n| !n.pending && !n.rows.is_empty()));
    let rows = f.view.read_with(&v, |r, _| r.navigation_rows());
    assert_eq!(rows[0].0, "Debug");
    assert!(rows.iter().any(|(l, _)| l == "Seed — rake db:seed"), "{rows:?}");
    assert!(rows.iter().any(|(l, _)| l == "Ruby: app/x.rb — ruby app/x.rb"), "{rows:?}");
    assert!(rows[2].0.contains("Enter debugs"), "{rows:?}");
    // Tab stays in the chooser; Escape closes it.
    v.simulate_keystrokes("tab");
    assert_eq!(f.view.read_with(&v, |r, _| r.session().state().navigation().map(|n| n.scope)), Some(code_core::navigation::Scope::Debug));
    v.simulate_keystrokes("escape");
    assert!(f.view.read_with(&v, |r, _| r.modal.is_none()));
    v.simulate_keystrokes("alt-shift-f10");
    settle(cx, &f, |r| r.session().state().navigation().is_some_and(|n| n.scope == code_core::navigation::Scope::Run && !n.pending));
    assert!(f.view.read_with(&v, |r, _| r.navigation_rows())[2].0.contains("Enter runs"));
}

#[gpui::test]
fn gui_the_breakpoint_condition_chooser_sets_the_caret_lines_condition(cx: &mut TestAppContext) {
    let (f, root) = ruby_project(cx);
    let mut v = visual(cx, &f);
    v.simulate_resize(size(px(900.0), px(500.0)));
    draw(&mut v);
    v.simulate_keystrokes("ctrl-shift-f8");
    v.simulate_input("b > 1");
    settle(cx, &f, |r| r.session().state().navigation().is_some_and(|n| !n.pending && !n.rows.is_empty()));
    let rows = f.view.read_with(&v, |r, _| r.navigation_rows());
    assert_eq!(rows[0].0, "Breakpoint Condition");
    v.simulate_keystrokes("enter");
    draw(&mut v);
    assert_eq!(f.view.read_with(&v, |r, _| r.session().state().breakpoints().at(&root.join("app/x.rb"), 0).and_then(|b| b.condition.clone())).as_deref(), Some("b > 1"));
    assert_eq!(painted(&mut v, &f), [(0, 0, '◆')]);
}
