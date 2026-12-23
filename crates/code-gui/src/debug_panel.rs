//! The debug view's second column, as RubyMine's debugger draws it beside the frames: tabs (Threads & Variables,
//! Console, Breakpoints), the evaluate line at the top of the variables (Enter evaluates into the first row, Shift+Enter
//! watches), and the variables tree with the watches and the frame's scopes. The first column is the results list
//! (the thread and its whole stack). The core holds the tab, the line's text and the selected row; the caret and which
//! part has the keys are kept here.
use super::*;
use code_core::session::{DebugCommand, DebugTab, PaneRow, VarSource};
use lenz_content::field_edit::Cursor;

/// What has the keys in the debug panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DebugFocus {
    #[default]
    List,
    Evaluate,
    Pane,
}

#[derive(Clone)]
pub(super) struct DebugPaneLayout {
    pub tabs: Vec<(Bounds<Pixels>, DebugTab, bool)>,
    pub evaluate: Option<Bounds<Pixels>>,
    pub rows: Vec<(Bounds<Pixels>, usize, PaneRow, bool)>,
    pub area: Bounds<Pixels>,
    /// The first row shown, how many fit, and the selected row it was laid out for.
    pub first: usize,
    pub fits: usize,
    pub at: Option<usize>,
    text: String,
    cursor: Cursor,
    focus: DebugFocus,
    focused: bool,
    char_w: f32,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds { origin: gpui::point(px(x), px(y)), size: gpui::size(px(w.max(0.0)), px(h.max(0.0))) }
}

/// The tabs of the second column; Frames only when the panel is too narrow for two columns.
fn tabs(two_columns: bool) -> Vec<DebugTab> {
    DebugTab::ALL.into_iter().filter(|t| *t != DebugTab::Frames || !two_columns).collect()
}

impl ReaderView {
    /// Whether the results panel shows the debug view.
    pub(super) fn debug_panel_shown(&self) -> bool {
        self.session.state().results().is_some_and(|r| r.is_debug())
    }

    /// The second column, laid out in `area` (the preview's place).
    pub(super) fn debug_pane_layout(&self, area: Bounds<Pixels>, two_columns: bool) -> Option<DebugPaneLayout> {
        if !self.debug_panel_shown() { return None }
        let state = self.session.state();
        let lh = line_h();
        let cw = self.char_w.max(1.0);
        let (x, y, w, h) = (f32::from(area.origin.x), f32::from(area.origin.y), f32::from(area.size.width), f32::from(area.size.height));
        let current = state.debug().map_or(DebugTab::Breakpoints, |d| d.tab);
        let mut tx = x + 6.0;
        let tabs = tabs(two_columns).into_iter().map(|t| {
            let tw = (t.label().chars().count() as f32 + 2.0) * cw;
            let b = rect(tx, y, tw, lh);
            tx += tw + 2.0;
            (b, t, t == current || (current == DebugTab::Frames && two_columns && t == DebugTab::Variables))
        }).collect();
        let mut top = y + lh + 2.0;
        let shows_variables = state.debug().is_some() && matches!(current, DebugTab::Variables) || current == DebugTab::Frames && two_columns && state.debug().is_some();
        let evaluate = shows_variables.then(|| { let b = rect(x + 6.0, top, (w - 12.0).max(0.0), lh + 4.0); top += lh + 8.0; b });
        let pane = state.debug_pane();
        let at = state.debug().and_then(|d| d.pane_at);
        let fits = (((y + h - top) / lh).floor().max(0.0)) as usize;
        let first = self.debug_pane_scroll.min(pane.len().saturating_sub(fits.max(1)));
        // A newly selected row comes into view; otherwise the wheel's place stays.
        let first = match at.filter(|_| at != self.debug_pane_revealed) {
            Some(a) if a < first => a,
            Some(a) if fits > 0 && a >= first + fits => a + 1 - fits,
            _ => first,
        };
        let rows = pane.into_iter().enumerate().skip(first).take(fits).map(|(i, row)| {
            (rect(x, top + (i - first) as f32 * lh, w, lh), i, row, Some(i) == at)
        }).collect();
        let text = state.debug().map(|d| d.evaluate.clone()).unwrap_or_default();
        Some(DebugPaneLayout { tabs, evaluate, rows, area, first, fits, at, cursor: self.debug_eval_cursor, text, focus: self.debug_focus, focused: self.results_focus, char_w: cw })
    }

    /// The wheel over the variables (and the console, the breakpoints): they scroll, a line at a time from a
    /// trackpad's pixels. True when it was there.
    pub(super) fn debug_pane_wheel(&mut self, ev: &gpui::ScrollEvent, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.debug_pane_drawn.as_ref().filter(|l| l.area.contains(&ev.position)) else { return false };
        let (first, fits) = (l.first, l.fits);
        self.debug_pane_wheel += match ev.delta { gpui::ScrollDelta::Pixels(p) => -f32::from(p.y) / line_h(), gpui::ScrollDelta::Lines(l) => -l.y * 3.0 };
        let lines = self.debug_pane_wheel.trunc();
        self.debug_pane_wheel -= lines;
        let last = self.session.state().debug_pane().len().saturating_sub(fits.max(1));
        self.debug_pane_scroll = (first as f32 + lines).clamp(0.0, last as f32) as usize;
        cx.notify();
        true
    }

    /// Give the evaluate line the keys (Show Debugger), its text selected.
    pub(super) fn focus_debug_evaluate(&mut self, cx: &mut Context<Self>) {
        self.results_focus = true;
        self.tree_focus = false;
        let variables = self.session.state().debug().is_some_and(|d| matches!(d.tab, DebugTab::Variables | DebugTab::Frames));
        if !variables { self.debug(DebugCommand::Tab(DebugTab::Variables), cx) }
        self.debug_focus = DebugFocus::Evaluate;
        self.debug_eval_cursor = Cursor::at(None, true, self.session.state().debug().map_or("", |d| d.evaluate.as_str()));
        cx.notify();
    }

    /// The key a debugger button names beside its label, from the keymap (Hide and × have none).
    pub(super) fn debug_button_key(&self, id: CommandId) -> Option<String> {
        if matches!(id, CommandId::ToggleResults | CommandId::CloseResults) { return None }
        self.session.key_hint(id)
    }

    fn debug(&mut self, command: DebugCommand, cx: &mut Context<Self>) {
        self.dispatch(Command::Debug(command), cx);
    }

    /// The evaluate line's text and caret, when it has the keys: the native text input's field.
    pub(super) fn debug_evaluate_field(&self) -> Option<(&str, Cursor)> {
        if !self.results_focus || self.debug_focus != DebugFocus::Evaluate || !self.debug_panel_shown() { return None }
        let d = self.session.state().debug()?;
        Some((d.evaluate.as_str(), self.debug_eval_cursor))
    }

    /// Edit the evaluate line (keys and the platform's text input alike).
    pub(super) fn debug_evaluate_command(&mut self, command: lenz_content::field_edit::Command, cx: &mut Context<Self>) -> bool {
        let Some((text, cursor)) = self.debug_evaluate_field() else { return false };
        let mut text = text.to_owned();
        let mut cursor = cursor;
        let outcome = cursor.execute(&mut text, command.first_line());
        self.debug_eval_cursor = cursor;
        self.field_native_notify |= if outcome.changed { 3 } else { 2 };
        if let Some(copy) = outcome.copy { self.dispatch(Command::CopyText(copy), cx) }
        if outcome.changed { self.debug(DebugCommand::SetEvaluate(text), cx) }
        cx.notify();
        true
    }

    fn debug_tab_keys(&mut self, key: &str, alt: bool, cx: &mut Context<Self>) -> bool {
        if !alt { return false }
        let two = self.panel_list_w < self.width;
        let tabs = tabs(two);
        let Some(i) = key.parse::<usize>().ok().filter(|i| (1..=tabs.len()).contains(i)) else { return false };
        self.debug(DebugCommand::Tab(tabs[i - 1]), cx);
        true
    }

    /// Keys while the debug panel has focus: true when they were its. The list keeps its own (arrows, Enter).
    pub(super) fn debug_panel_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.debug_panel_shown() { return false }
        let k = &ev.keystroke;
        let key = k.key.as_str();
        if self.debug_tab_keys(key, k.modifiers.alt, cx) { return true }
        let variables = self.session.state().debug().is_some_and(|d| matches!(d.tab, DebugTab::Variables | DebugTab::Frames));
        if key == "tab" {
            let order: Vec<DebugFocus> = [DebugFocus::List, DebugFocus::Evaluate, DebugFocus::Pane].into_iter().filter(|f| *f != DebugFocus::Evaluate || variables).collect();
            let i = order.iter().position(|f| *f == self.debug_focus).unwrap_or(0);
            // Past the last part (or before the first), Tab does what it does elsewhere in the results panel.
            if !k.modifiers.shift && i + 1 == order.len() || k.modifiers.shift && i == 0 { self.debug_focus = DebugFocus::List; return false }
            self.debug_focus = order[if k.modifiers.shift { i - 1 } else { i + 1 }];
            if self.debug_focus == DebugFocus::Evaluate { self.debug_eval_cursor = Cursor::at(None, true, self.session.state().debug().map_or("", |d| d.evaluate.as_str())) }
            if self.debug_focus == DebugFocus::Pane && self.session.state().debug().is_some_and(|d| d.pane_at.is_none()) { self.debug(DebugCommand::PaneSelect(0), cx) }
            cx.notify();
            return true;
        }
        match self.debug_focus {
            DebugFocus::List => false,
            DebugFocus::Evaluate => {
                match key {
                    "enter" => { self.debug(if k.modifiers.shift { DebugCommand::WatchLine } else { DebugCommand::EvaluateLine }, cx); self.debug_eval_cursor = Cursor::at(None, true, self.session.state().debug().map_or("", |d| d.evaluate.as_str())); }
                    "escape" => { self.debug_focus = DebugFocus::List; cx.notify(); }
                    "down" => { self.debug_focus = DebugFocus::Pane; self.debug(DebugCommand::PaneSelect(0), cx); }
                    _ => {
                        if let Some(command) = lenz_gpui::field::command(ev, cx) { self.debug_evaluate_command(command, cx); }
                    }
                }
                true
            }
            DebugFocus::Pane => {
                let n = self.session.state().debug_pane().len();
                let at = self.session.state().debug().and_then(|d| d.pane_at);
                match key {
                    "up" if at == Some(0) && variables => { self.debug_focus = DebugFocus::Evaluate; cx.notify(); }
                    "up" => self.debug(DebugCommand::PaneSelect(at.map_or(0, |a| a.saturating_sub(1))), cx),
                    "down" => self.debug(DebugCommand::PaneSelect(at.map_or(0, |a| (a + 1).min(n.saturating_sub(1)))), cx),
                    "enter" | "right" | "left" => if let Some(a) = at {
                        let row = self.session.state().debug_pane().get(a).cloned();
                        let open = matches!(&row, Some(PaneRow::Variable { fold: code_core::debug::Fold::Open, .. }));
                        let closed = matches!(&row, Some(PaneRow::Variable { fold: code_core::debug::Fold::Closed, .. }));
                        if key == "enter" || key == "right" && closed || key == "left" && open { self.debug(DebugCommand::PaneActivate(a), cx) }
                    },
                    "delete" | "backspace" => if self.session.disabled(CommandId::RemoveWatch).is_none()
                        && let code_core::actions::CatalogAction::Command(c) = self.session.action(CommandId::RemoveWatch) { self.dispatch(c, cx) },
                    "escape" => { self.debug_focus = DebugFocus::List; cx.notify(); }
                    _ => return false,
                }
                true
            }
        }
    }

    /// A click in the second column: true when it was there.
    pub(super) fn debug_pane_click(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.debug_pane_drawn.take() else { return false };
        let point = ev.position;
        let hit = l.area.contains(&point);
        let result = (|| {
            if !hit { return false }
            self.results_focus = true;
            self.tree_focus = false;
            if let Some((_, t, _)) = l.tabs.iter().find(|(b, _, _)| b.contains(&point)) { self.debug(DebugCommand::Tab(*t), cx); return true }
            if let Some(b) = l.evaluate.filter(|b| b.contains(&point)) {
                self.debug_focus = DebugFocus::Evaluate;
                let view = lenz_gpui::field::View { text: &l.text, cursor: Cursor::at(None, false, &l.text), bounds: rect(f32::from(b.origin.x) + 6.0, f32::from(b.origin.y) + 2.0, (f32::from(b.size.width) - 12.0).max(0.0), line_h()), char_w: l.char_w, active: true };
                let at = lenz_gpui::field::hit_test(view, point, window, self.metrics());
                self.debug_eval_cursor = Cursor { caret: Some(at), anchor: None };
                cx.notify();
                return true;
            }
            if let Some((b, i, row, _)) = l.rows.iter().find(|(b, ..)| b.contains(&point)) {
                self.debug_focus = DebugFocus::Pane;
                // The chevron opens or closes; a double-click does too, or opens a breakpoint's line.
                let on_chevron = match row { PaneRow::Variable { depth, .. } => {
                    let col = ((f32::from(point.x) - f32::from(b.origin.x) - 8.0) / l.char_w).floor() as i32;
                    col == 2 * *depth as i32 || col == 2 * *depth as i32 + 1
                } _ => false };
                if on_chevron || ev.click_count >= 2 { self.debug(DebugCommand::PaneActivate(*i), cx) } else { self.debug(DebugCommand::PaneSelect(*i), cx) }
                return true;
            }
            cx.notify();
            true
        })();
        self.debug_pane_drawn = Some(l);
        result
    }
}

impl DebugPaneLayout {
    pub(super) fn paint(&self, window: &mut Window, cx: &mut App, m: Metrics, p: &lenz_content::theme::Palette) {
        let lh = line_h();
        let cw = self.char_w;
        let (ax, ay, aw, ah) = (f32::from(self.area.origin.x), f32::from(self.area.origin.y), f32::from(self.area.size.width), f32::from(self.area.size.height));
        window.with_content_mask(Some(gpui::ContentMask { bounds: rect(ax, ay, aw, ah) }), |window| {
            let bold = Font { weight: gpui::FontWeight::BOLD, ..m.font.clone() };
            for (b, tab, current) in &self.tabs {
                let (x, y, w, _) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), 0.0);
                if *current {
                    lenz_gpui::fill(window, x, y + lh - 2.0, w, 2.0, p.accent);
                }
                let font = if *current { Metrics { font: &bold, ..m } } else { m };
                lenz_gpui::text(window, cx, font, x + cw, y, tab.label(), if *current { p.fg } else { p.dim });
            }
            lenz_gpui::fill(window, ax, ay + lh, aw, 1.0, p.border);
            if let Some(b) = self.evaluate {
                let (x, y, w, h) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
                let active = self.focused && self.focus == DebugFocus::Evaluate;
                lenz_gpui::popup::field(window, x, y, w, h, if active { p.accent } else { p.border }, p.bg);
                let inner = rect(x + 6.0, y + 2.0, (w - 12.0).max(0.0), lh);
                if self.text.is_empty() && !active {
                    lenz_gpui::text(window, cx, m, x + 6.0, y + 2.0, &code_core::chrome::ellipsize("Evaluate expression (Enter) or add a watch (Shift+Enter)", ((w - 12.0) / cw).max(0.0) as usize), p.dim);
                } else {
                    lenz_gpui::field::paint(lenz_gpui::field::View { text: &self.text, cursor: if active { self.cursor } else { Cursor::at(Some(0), false, &self.text) }, bounds: inner, char_w: cw, active }, window, cx, m, p);
                }
            }
            for (b, _, row, selected) in &self.rows {
                let (x, y, w, _) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), 0.0);
                if *selected { lenz_gpui::fill(window, x, y, w, lh, if self.focused && self.focus == DebugFocus::Pane { p.selected_bg } else { p.fold_bg }) }
                let mut tx = x + 8.0;
                match row {
                    PaneRow::Variable { depth, name, value, kind, fold, source, .. } => {
                        tx += *depth as f32 * 2.0 * cw;
                        let chevron = match fold { code_core::debug::Fold::Closed => "▸", code_core::debug::Fold::Open => "▾", code_core::debug::Fold::Loading => "…", code_core::debug::Fold::Leaf => " " };
                        lenz_gpui::text(window, cx, m, tx, y, chevron, p.dim);
                        tx += 2.0 * cw;
                        let lead = match source { VarSource::Evaluated if *depth == 0 => "› ", VarSource::Watch(_) if *depth == 0 => "◉ ", _ => "" };
                        if !lead.is_empty() { lenz_gpui::text(window, cx, m, tx, y, lead, p.accent); tx += 2.0 * cw; }
                        let error = kind.as_deref() == Some("error");
                        // A scope's heading has no value: its name alone.
                        if value.is_empty() && kind.is_none() {
                            lenz_gpui::text(window, cx, m, tx, y, name, p.fg);
                            continue;
                        }
                        lenz_gpui::text(window, cx, m, tx, y, name, p.accent);
                        tx += (name.chars().count() as f32 + 1.0) * cw;
                        lenz_gpui::text(window, cx, m, tx, y, "=", p.dim);
                        tx += 2.0 * cw;
                        if let Some(k) = kind.as_deref().filter(|k| !error && !k.is_empty()) {
                            let shown = format!("{{{k}}}");
                            lenz_gpui::text(window, cx, m, tx, y, &shown, p.dim);
                            tx += (shown.chars().count() as f32 + 1.0) * cw;
                        }
                        let room = ((x + w - tx) / cw).max(0.0) as usize;
                        lenz_gpui::text(window, cx, m, tx, y, &code_core::chrome::ellipsize(value, room), if error { p.readable_on(p.error, p.bg) } else { p.fg });
                    }
                    PaneRow::Console { kind, text } => {
                        let (lead, color) = match kind {
                            code_core::debug::ConsoleKind::Input => ("› ", p.accent),
                            code_core::debug::ConsoleKind::Error => ("! ", p.readable_on(p.error, p.bg)),
                            code_core::debug::ConsoleKind::Info => ("· ", p.dim),
                            _ => ("  ", p.fg),
                        };
                        lenz_gpui::text(window, cx, m, tx, y, &code_core::chrome::ellipsize(&format!("{lead}{text}"), ((w - 16.0) / cw).max(0.0) as usize), color);
                    }
                    PaneRow::Breakpoint { place, code, text, enabled, .. } => {
                        // ● where, then its code dimmed, then what it does besides stopping.
                        lenz_gpui::text(window, cx, m, tx, y, if *enabled { "●" } else { "○" }, if *enabled { p.error } else { p.dim });
                        let room = ((w - 16.0) / cw - 2.0).max(0.0) as usize;
                        let mut x = tx + 2.0 * cw;
                        for (part, color) in [(place.as_str(), if *enabled { p.fg } else { p.dim }), (code.as_str(), p.dim), (text.as_str(), p.accent)] {
                            if part.is_empty() { continue }
                            let used = ((x - tx) / cw) as usize;
                            let shown = code_core::chrome::ellipsize(part, room.saturating_sub(used));
                            lenz_gpui::text(window, cx, m, x, y, &shown, color);
                            x += (shown.chars().count() as f32 + 3.0) * cw;
                        }
                    }
                    PaneRow::Note(text) => lenz_gpui::text(window, cx, m, tx, y, &code_core::chrome::ellipsize(text, ((w - 16.0) / cw).max(0.0) as usize), p.dim),
                }
            }
        });
    }
}
