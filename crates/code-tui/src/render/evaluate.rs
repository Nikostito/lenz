//! The Evaluate window's cells; its keys and clicks are in `crate::evaluate_window`.
use super::*;
use crate::app::Modal;
use crate::evaluate_window::EvaluateGeometry;
use code_core::chrome::multiline;
use code_core::session::PaneRow;
use lenz_content::field_edit::Cursor;

impl App {
    pub(super) fn draw_evaluate(&mut self, frame: &mut ratatui::Frame, geometry: &mut Geometry, p: &Palette) {
        let Some(Modal { kind: Prompt::Evaluate { result_focus }, editors, .. }) = self.modal.as_ref() else { return };
        let (result_focus, cursor) = (*result_focus, editors[0]);
        let state = self.session.state();
        let Some(window) = state.evaluate_window() else { return };
        let screen = frame.area();
        let area = centered(screen, screen.width.saturating_sub(2).min(100), screen.height.saturating_sub(2).min(30));
        geometry.modal = area;
        let mut g = EvaluateGeometry::default();
        if area.is_empty() { geometry.evaluate = g; return }
        lenz_terminal_ui::frame::dialog(frame.buffer_mut(), area, "Evaluate", p);
        let content = inner(area);
        if content.height < 3 || content.width < 4 { geometry.evaluate = g; return }
        line(frame.buffer_mut(), Rect::new(content.x, content.y, content.width, 1), "Code fragment: Enter evaluates · Ctrl+O or Alt+Enter new line · Tab the result · Esc closes", style(p.dim, p.status_bg));
        let body = content.height.saturating_sub(3);
        let code_h = (body * 2 / 5).clamp(1, 10).min(body.max(1));
        let code = Rect::new(content.x, content.y + 1, content.width, code_h);
        fill(frame.buffer_mut(), code, style(p.fg, p.bg));
        let text = &window.text;
        let cursor = cursor.unwrap_or_else(|| Cursor::at(None, false, text));
        let caret = cursor.caret(text);
        let (caret_line, _) = multiline::line_col(text, caret);
        let first_line = caret_line.saturating_sub((code_h as usize).saturating_sub(1));
        let mut start = 0;
        for (n, l) in text.split('\n').enumerate() {
            let end = start + l.len();
            if n >= first_line && n < first_line + code_h as usize {
                let r = Rect::new(code.x, code.y + (n - first_line) as u16, code.width, 1);
                let here = !result_focus && caret >= start && caret <= end;
                if here {
                    let local = Cursor { caret: Some(caret - start), anchor: cursor.anchor.filter(|a| *a >= start && *a <= end).map(|a| a - start) };
                    lenz_terminal_ui::paint(frame, lenz_terminal_ui::Field { text: l, cursor: local, area: r, active: true }, style(p.fg, p.bg), style(p.fg, p.selected_bg));
                } else {
                    line(frame.buffer_mut(), r, l, style(p.fg, p.bg));
                }
            }
            start = end + 1;
        }
        g.code = code;
        g.first_line = first_line;
        let result_y = code.bottom();
        if result_y < content.bottom() {
            line(frame.buffer_mut(), Rect::new(content.x, result_y, content.width, 1), "Result:", style(p.dim, p.status_bg));
        }
        let footer_y = content.bottom().saturating_sub(1);
        let rows_area = Rect::new(content.x, result_y + 1, content.width, footer_y.saturating_sub(result_y + 1));
        let rows = state.evaluate_rows();
        let at = window.at;
        let fits = rows_area.height as usize;
        let first = match at { Some(a) if fits > 0 && a >= fits => a + 1 - fits, _ => 0 };
        for (i, row) in rows.iter().enumerate().skip(first).take(fits) {
            let r = Rect::new(rows_area.x, rows_area.y + (i - first) as u16, rows_area.width, 1);
            let bg = if Some(i) == at { if result_focus { p.selected_bg } else { p.fold_bg } } else { p.status_bg };
            fill(frame.buffer_mut(), r, style(p.fg, bg));
            let mut depth = 0;
            match row {
                PaneRow::Variable { depth: d, name, value, kind, fold, .. } => {
                    depth = *d;
                    let chevron = match fold { code_core::debug::Fold::Closed => "▸", code_core::debug::Fold::Open => "▾", code_core::debug::Fold::Loading => "…", code_core::debug::Fold::Leaf => " " };
                    let error = kind.as_deref() == Some("error");
                    let k = kind.as_deref().filter(|k| !error && !k.is_empty()).map(|k| format!("{{{k}}} ")).unwrap_or_default();
                    let head = format!(" {}{chevron} ", "  ".repeat(*d as usize));
                    let buf = frame.buffer_mut();
                    line(buf, r, &head, style(p.dim, bg));
                    let mut x = r.x + unicode_width::UnicodeWidthStr::width(head.as_str()) as u16;
                    for (s, st) in [(name.clone(), style(p.accent, bg)), (" = ".into(), style(p.dim, bg)), (k, style(p.dim, bg)), (value.clone(), style(if error { p.readable_on(p.error, bg) } else { p.fg }, bg))] {
                        if x >= r.right() { break }
                        line(buf, Rect::new(x, r.y, r.right() - x, 1), &s, st);
                        x = x.saturating_add(unicode_width::UnicodeWidthStr::width(s.as_str()) as u16);
                    }
                }
                PaneRow::Note(t) | PaneRow::Console { text: t, .. } | PaneRow::Breakpoint { text: t, .. } => line(frame.buffer_mut(), r, &format!(" {t}"), style(p.dim, bg)),
            }
            g.rows.push((r, i, depth));
        }
        let mut x = content.right();
        for (label, close) in [("[Close Esc]", true), ("[Evaluate Enter]", false)] {
            let w = label.chars().count() as u16;
            if x < content.x + w { break }
            x -= w;
            let r = Rect::new(x, footer_y, w, 1);
            line(frame.buffer_mut(), r, label, if close { style(p.fg, p.status_bg) } else { style(p.fg, p.selected_bg).add_modifier(Modifier::BOLD) });
            g.buttons.push((r, close));
            x = x.saturating_sub(1);
        }
        geometry.evaluate = g;
    }
}
