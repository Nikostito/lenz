//! The Evaluate window, as RubyMine's: a code fragment (an expression, or a method pasted and called) above its
//! answer, a tree to open. Enter evaluates, Shift+Enter starts a new line, Tab moves between the code and the answer,
//! Escape closes. The core holds the code and the answer; the caret is kept here.
use super::*;
use code_core::chrome::multiline;
use code_core::session::{DebugCommand, PaneRow};
use lenz_content::field_edit::Cursor;

#[derive(Clone)]
pub(super) struct EvaluateLayout {
    pub bounds: Bounds<Pixels>,
    pub code: Bounds<Pixels>,
    pub rows: Vec<(Bounds<Pixels>, usize, PaneRow, bool)>,
    pub buttons: [(Bounds<Pixels>, &'static str); 2],
    text: String,
    cursor: Cursor,
    first_line: usize,
    code_lines: usize,
    result_focus: bool,
    char_w: f32,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds { origin: gpui::point(px(x), px(y)), size: gpui::size(px(w.max(0.0)), px(h.max(0.0))) }
}

impl ReaderView {
    /// Open or close the window with the core's.
    pub(super) fn sync_evaluate_window(&mut self) {
        let open = self.session.state().evaluate_window().is_some();
        match (open, &self.modal) {
            (true, None) => {
                let text = self.session.state().evaluate_window().map(|w| w.text.clone()).unwrap_or_default();
                self.modal = Some(Modal::Evaluate { cursor: Cursor::at(None, true, &text), result_focus: false });
            }
            (false, Some(Modal::Evaluate { .. })) => self.modal = None,
            _ => {}
        }
    }

    fn window_text(&self) -> String {
        self.session.state().evaluate_window().map(|w| w.text.clone()).unwrap_or_default()
    }

    /// Edit the code: what the shared field path does, with the lines kept (a pasted method stays one).
    pub(super) fn evaluate_text_command(&mut self, command: lenz_content::field_edit::Command, cx: &mut Context<Self>) -> bool {
        let Some(Modal::Evaluate { cursor, result_focus: false }) = self.modal.as_ref() else { return false };
        let mut cursor = *cursor;
        let mut text = self.window_text();
        let outcome = multiline::execute(&mut cursor, &mut text, command);
        if let Some(Modal::Evaluate { cursor: c, .. }) = &mut self.modal { *c = cursor }
        self.field_native_notify |= if outcome.changed { 3 } else { 2 };
        if let Some(copy) = outcome.copy { self.dispatch(Command::CopyText(copy), cx) }
        if outcome.changed { self.dispatch(Command::Debug(DebugCommand::SetWindowText(text)), cx) }
        cx.notify();
        true
    }

    /// The window's own keys (Enter, Shift+Enter, the line moves, Tab, Escape); the rest edit the code.
    pub(super) fn evaluate_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(Modal::Evaluate { cursor, result_focus }) = self.modal.clone() else { return false };
        let k = &ev.keystroke;
        let key = k.key.as_str();
        let set = |v: &mut Self, c: Cursor, r: bool| if let Some(Modal::Evaluate { cursor, result_focus }) = &mut v.modal { *cursor = c; *result_focus = r };
        match key {
            "escape" => { self.dispatch(Command::Debug(DebugCommand::CloseEvaluate), cx); return true }
            "tab" => { set(self, cursor, !result_focus); if !result_focus && self.session.state().evaluate_window().is_some_and(|w| w.at.is_none()) { self.dispatch(Command::Debug(DebugCommand::WindowSelect(0)), cx) } cx.notify(); return true }
            _ => {}
        }
        if result_focus {
            let n = self.session.state().evaluate_rows().len();
            let at = self.session.state().evaluate_window().and_then(|w| w.at);
            let row = at.and_then(|a| self.session.state().evaluate_rows().get(a).cloned());
            let fold = match &row { Some(PaneRow::Variable { fold, .. }) => Some(*fold), _ => None };
            match key {
                "up" => self.dispatch(Command::Debug(DebugCommand::WindowSelect(at.map_or(0, |a| a.saturating_sub(1)))), cx),
                "down" => self.dispatch(Command::Debug(DebugCommand::WindowSelect(at.map_or(0, |a| (a + 1).min(n.saturating_sub(1))))), cx),
                "enter" => if let Some(a) = at { self.dispatch(Command::Debug(DebugCommand::WindowActivate(a)), cx) },
                "right" if fold == Some(code_core::debug::Fold::Closed) => if let Some(a) = at { self.dispatch(Command::Debug(DebugCommand::WindowActivate(a)), cx) },
                "left" if fold == Some(code_core::debug::Fold::Open) => if let Some(a) = at { self.dispatch(Command::Debug(DebugCommand::WindowActivate(a)), cx) },
                _ => {}
            }
            cx.notify();
            return true;
        }
        let text = self.window_text();
        let caret = cursor.caret(&text);
        let shift = k.modifiers.shift;
        let moved = |at: usize| Cursor { caret: Some(at), anchor: if shift { Some(cursor.anchor.unwrap_or(caret)) } else { None } };
        match key {
            "enter" if shift => { self.evaluate_text_command(lenz_content::field_edit::Command::Insert("\n".into()), cx); }
            "enter" => { self.dispatch(Command::Debug(DebugCommand::EvaluateWindow), cx); }
            "up" | "down" => {
                match multiline::vertical(&text, caret, key == "down") {
                    Some(at) => set(self, moved(at), false),
                    None if key == "down" => { set(self, cursor, true); self.dispatch(Command::Debug(DebugCommand::WindowSelect(0)), cx) }
                    None => {}
                }
            }
            "home" | "end" if !k.modifiers.control && !k.modifiers.platform => set(self, moved(multiline::line_edge(&text, caret, key == "end")), false),
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn evaluate_layout(&self) -> Option<EvaluateLayout> {
        let Some(Modal::Evaluate { cursor, result_focus }) = self.modal.clone() else { return None };
        let state = self.session.state();
        let window = state.evaluate_window()?;
        let lh = line_h();
        let cw = self.char_w.max(1.0);
        let w = (self.width - 24.0).clamp(0.0, 860.0);
        let h = (self.height - 24.0).clamp(0.0, 600.0);
        let (x, y) = ((self.width - w) / 2.0, (self.height - h) / 2.0);
        let pad = if h < 300.0 { 6.0 } else { 14.0 };
        let footer_h = lh + 10.0;
        let body = (h - 2.0 * pad - lh - 8.0 - footer_h - 8.0).max(0.0);
        // The code gets two-fifths of the room (four lines at least, when there is room), the answer the rest.
        let code_lines = (((body * 0.4) / lh).floor() as usize).clamp(1, 12);
        let code_top = y + pad + 2.0 * lh + 6.0;
        let code = rect(x + pad, code_top, w - 2.0 * pad, code_lines as f32 * lh + 8.0);
        let (line, _) = multiline::line_col(&window.text, cursor.caret(&window.text));
        let first_line = line.saturating_sub(code_lines.saturating_sub(1));
        let rows_top = code_top + code_lines as f32 * lh + 8.0 + lh + 10.0;
        let footer_y = y + h - pad - footer_h;
        let fits = (((footer_y - 6.0 - rows_top) / lh).floor().max(0.0)) as usize;
        let at = window.at;
        let all = state.evaluate_rows();
        let first = match at { Some(a) if fits > 0 && a >= fits => a + 1 - fits, _ => 0 };
        let rows = all.into_iter().enumerate().skip(first).take(fits).map(|(i, r)| (rect(x + pad, rows_top + (i - first) as f32 * lh, w - 2.0 * pad, lh), i, r, Some(i) == at)).collect();
        let bw = 12.0 * cw;
        let buttons = [(rect(x + w - pad - 2.0 * bw - 8.0, footer_y, bw, footer_h), "Evaluate"), (rect(x + w - pad - bw, footer_y, bw, footer_h), "Close")];
        Some(EvaluateLayout { bounds: rect(x, y, w, h), code, rows, buttons, text: window.text.clone(), cursor, first_line, code_lines, result_focus, char_w: cw })
    }

    /// A click in the window: true when it is open.
    pub(super) fn evaluate_click(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.evaluate_layout() else { return false };
        let point = ev.position;
        if let Some((_, label)) = l.buttons.iter().find(|(b, _)| b.contains(&point)) {
            self.dispatch(Command::Debug(if *label == "Close" { DebugCommand::CloseEvaluate } else { DebugCommand::EvaluateWindow }), cx);
            return true;
        }
        if l.code.contains(&point) {
            let lh = line_h();
            let line = l.first_line + ((f32::from(point.y) - f32::from(l.code.origin.y) - 4.0) / lh).floor().max(0.0) as usize;
            let column = ((f32::from(point.x) - f32::from(l.code.origin.x) - 8.0) / l.char_w).round().max(0.0) as usize;
            let at = match multiline::line_at(&l.text, line) {
                Some((start, text)) => start + text.char_indices().nth(column).map_or(text.len(), |(i, _)| i),
                None => l.text.len(),
            };
            if let Some(Modal::Evaluate { cursor, result_focus }) = &mut self.modal { *cursor = Cursor { caret: Some(at), anchor: None }; *result_focus = false }
            cx.notify();
            return true;
        }
        if let Some((b, i, row, _)) = l.rows.iter().find(|(b, ..)| b.contains(&point)) {
            if let Some(Modal::Evaluate { result_focus, .. }) = &mut self.modal { *result_focus = true }
            let on_chevron = matches!(row, PaneRow::Variable { depth, .. } if {
                let col = ((f32::from(point.x) - f32::from(b.origin.x) - 8.0) / l.char_w).floor() as i32;
                col == 2 * *depth as i32 || col == 2 * *depth as i32 + 1
            });
            self.dispatch(Command::Debug(if on_chevron || ev.click_count >= 2 { DebugCommand::WindowActivate(*i) } else { DebugCommand::WindowSelect(*i) }), cx);
            return true;
        }
        true
    }
}

impl EvaluateLayout {
    pub(super) fn paint(&self, window: &mut Window, cx: &mut App, m: Metrics, p: &lenz_content::theme::Palette, x0: f32, y0: f32) {
        let lh = line_h();
        let cw = self.char_w;
        let b = |r: &Bounds<Pixels>| (x0 + f32::from(r.origin.x), y0 + f32::from(r.origin.y), f32::from(r.size.width), f32::from(r.size.height));
        let (x, y, w, h) = b(&self.bounds);
        let (bg, border) = p.raised();
        let pad = (f32::from(self.code.origin.x) - f32::from(self.bounds.origin.x)).max(0.0);
        let fit = |s: &str, width: f32| code_core::chrome::ellipsize(s, (width / cw).max(0.0) as usize);
        lenz_gpui::popup::surface(window, x, y, w, h, p);
        window.with_content_mask(Some(gpui::ContentMask { bounds: rect(x, y, w, h) }), |window| {
            let bold = Font { weight: gpui::FontWeight::BOLD, ..m.font.clone() };
            lenz_gpui::text(window, cx, Metrics { font: &bold, ..m }, x + pad, y + pad, "Evaluate", p.fg);
            let (cx0, cy0, cwid, chei) = b(&self.code);
            lenz_gpui::text(window, cx, m, cx0, cy0 - lh - 2.0, &fit("Code fragment:  Enter evaluates · Shift+Enter new line · Tab the result · Esc closes", cwid), p.dim);
            lenz_gpui::popup::field(window, cx0, cy0, cwid, chei, if self.result_focus { border } else { p.accent }, p.bg);
            let caret = self.cursor.caret(&self.text);
            let selection = self.cursor.selection(&self.text);
            let mut start = 0;
            for (n, line) in self.text.split('\n').enumerate() {
                let end = start + line.len();
                if n >= self.first_line && n < self.first_line + self.code_lines {
                    let ly = cy0 + 4.0 + (n - self.first_line) as f32 * lh;
                    let bounds = rect(cx0 + 8.0, ly, (cwid - 16.0).max(0.0), lh);
                    if let Some(sel) = selection.clone().filter(|s| s.start <= end && s.end >= start) {
                        let (from, to) = (sel.start.max(start) - start, sel.end.min(end) - start);
                        let col = |b: usize| line.get(..b).map_or(0, |t| t.chars().count()) as f32;
                        lenz_gpui::fill(window, cx0 + 8.0 + col(from) * cw, ly, ((col(to) - col(from)) * cw).max(if sel.end > end { cw / 2.0 } else { 0.0 }), lh, p.selected_bg);
                    }
                    let here = caret >= start && caret <= end && !self.result_focus;
                    let cursor = if here { Cursor { caret: Some(caret - start), anchor: None } } else { Cursor::at(Some(0), false, line) };
                    lenz_gpui::field::paint(lenz_gpui::field::View { text: line, cursor, bounds, char_w: cw, active: here }, window, cx, m, p);
                }
                start = end + 1;
            }
            lenz_gpui::text(window, cx, m, cx0, cy0 + chei + 6.0, "Result:", p.dim);
            for (r, _, row, selected) in &self.rows {
                let (rx, ry, rw, _) = b(r);
                if *selected { lenz_gpui::fill(window, rx, ry, rw, lh, if self.result_focus { p.selected_bg } else { p.fold_bg }) }
                match row {
                    PaneRow::Variable { depth, name, value, kind, fold, .. } => {
                        let mut tx = rx + 8.0 + *depth as f32 * 2.0 * cw;
                        let chevron = match fold { code_core::debug::Fold::Closed => "▸", code_core::debug::Fold::Open => "▾", code_core::debug::Fold::Loading => "…", code_core::debug::Fold::Leaf => " " };
                        lenz_gpui::text(window, cx, m, tx, ry, chevron, p.dim);
                        tx += 2.0 * cw;
                        let error = kind.as_deref() == Some("error");
                        lenz_gpui::text(window, cx, m, tx, ry, &fit(name, (rw / 3.0).max(cw)), p.accent);
                        tx += (name.chars().count().min((rw / 3.0 / cw) as usize) as f32 + 1.0) * cw;
                        lenz_gpui::text(window, cx, m, tx, ry, "=", p.dim);
                        tx += 2.0 * cw;
                        if let Some(k) = kind.as_deref().filter(|k| !error && !k.is_empty()) {
                            let shown = format!("{{{k}}}");
                            lenz_gpui::text(window, cx, m, tx, ry, &shown, p.dim);
                            tx += (shown.chars().count() as f32 + 1.0) * cw;
                        }
                        lenz_gpui::text(window, cx, m, tx, ry, &fit(value, rx + rw - tx), if error { p.readable_on(p.error, bg) } else { p.fg });
                    }
                    PaneRow::Note(text) => lenz_gpui::text(window, cx, m, rx + 8.0, ry, &fit(text, rw - 16.0), p.dim),
                    PaneRow::Console { text, .. } | PaneRow::Breakpoint { text, .. } => lenz_gpui::text(window, cx, m, rx + 8.0, ry, &fit(text, rw - 16.0), p.fg),
                }
            }
            for (i, (r, label)) in self.buttons.iter().enumerate() {
                let (bx, by, bw, bh) = b(r);
                lenz_gpui::popup::field(window, bx, by, bw, bh, if i == 0 { p.accent } else { border }, if i == 0 { p.menu_selected(bg) } else { bg });
                lenz_gpui::text(window, cx, m, bx + ((bw - label.len() as f32 * cw) / 2.0).max(0.0), by + ((bh - lh) / 2.0).max(0.0), label, p.fg);
            }
        });
    }
}
