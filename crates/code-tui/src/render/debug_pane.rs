//! The debug view's second column's cells; its keys and clicks are in `crate::debug_panel`.
use super::*;
use crate::debug_panel::{DebugFocus, DebugPaneGeometry};
use code_core::session::{DebugTab, PaneRow, VarSource};
use lenz_content::field_edit::Cursor;

impl App {
    /// Draw the second column in `area`; `narrow`: one column, Frames a tab of its own. Returns the area left for
    /// the frames list when the Frames tab shows (narrow only).
    pub(super) fn draw_debug_pane(&mut self, frame: &mut ratatui::Frame, geometry: &mut Geometry, area: Rect, narrow: bool, p: &Palette) -> Option<Rect> {
        let mut g = DebugPaneGeometry { area, narrow, ..Default::default() };
        if area.height == 0 || area.width == 0 { geometry.debug_pane = g; return None }
        let state = self.session.state();
        let current = state.debug().map_or(DebugTab::Breakpoints, |d| d.tab);
        let focused = self.focus == Focus::Results;
        let bg = p.sidebar_bg;
        fill(frame.buffer_mut(), area, style(p.fg, bg));
        // The tabs.
        let mut x = area.x + 1;
        for (n, t) in DebugTab::ALL.into_iter().filter(|t| *t != DebugTab::Frames || narrow).enumerate() {
            let on = t == current || (current == DebugTab::Frames && !narrow && t == DebugTab::Variables);
            let label = if area.width >= 70 { format!(" {} Alt+{} ", t.label(), n + 1) } else { format!(" {} ", t.label()) };
            let w = (label.chars().count() as u16).min(area.right().saturating_sub(x));
            if w == 0 { break }
            let r = Rect::new(x, area.y, w, 1);
            line(frame.buffer_mut(), r, &label, if on { style(p.fg, p.selected_bg).add_modifier(Modifier::BOLD) } else { style(p.dim, bg) });
            g.tabs.push((r, t));
            x += w + 1;
        }
        let mut top = area.y + 1;
        if narrow && current == DebugTab::Frames {
            geometry.debug_pane = g;
            return Some(Rect::new(area.x, top, area.width, area.bottom().saturating_sub(top)));
        }
        let variables = state.debug().is_some() && (current == DebugTab::Variables || current == DebugTab::Frames);
        if variables && top < area.bottom() {
            let r = Rect::new(area.x + 1, top, area.width.saturating_sub(2), 1);
            let active = focused && self.debug_focus == DebugFocus::Evaluate;
            fill(frame.buffer_mut(), r, style(p.fg, p.bg));
            let text = state.debug().map(|d| d.evaluate.clone()).unwrap_or_default();
            if text.is_empty() && !active {
                line(frame.buffer_mut(), r, "Evaluate expression (Enter) or add a watch (Alt+Enter)", style(p.dim, p.bg));
            } else {
                let cursor = if active { self.debug_eval.unwrap_or_else(|| Cursor::at(None, false, &text)) } else { Cursor::at(Some(0), false, &text) };
                lenz_terminal_ui::paint(frame, lenz_terminal_ui::Field { text: &text, cursor, area: r, active }, style(p.fg, p.bg).add_modifier(if active { Modifier::UNDERLINED } else { Modifier::empty() }), style(p.fg, p.selected_bg));
            }
            g.evaluate = Some(r);
            top += 1;
        }
        let rows_area = Rect::new(area.x, top, area.width, area.bottom().saturating_sub(top));
        let pane = state.debug_pane();
        let at = state.debug().and_then(|d| d.pane_at);
        let fits = rows_area.height as usize;
        // A newly selected row comes into view; otherwise the wheel's place stays.
        if let Some(a) = at.filter(|_| at != self.debug_pane_revealed) {
            if a < self.debug_pane_top { self.debug_pane_top = a }
            if fits > 0 && a >= self.debug_pane_top + fits { self.debug_pane_top = a + 1 - fits }
        }
        self.debug_pane_revealed = at;
        self.debug_pane_top = self.debug_pane_top.min(pane.len().saturating_sub(fits.max(1)));
        for (i, row) in pane.iter().enumerate().skip(self.debug_pane_top).take(fits) {
            let r = Rect::new(rows_area.x, rows_area.y + (i - self.debug_pane_top) as u16, rows_area.width, 1);
            let selected = Some(i) == at;
            let rbg = if selected { if focused && self.debug_focus == DebugFocus::Pane { p.selected_bg } else { p.fold_bg } } else { bg };
            fill(frame.buffer_mut(), r, style(p.fg, rbg));
            let buf = frame.buffer_mut();
            let mut depth = 0;
            match row {
                PaneRow::Variable { depth: d, name, value, kind, fold, source, .. } => {
                    depth = *d;
                    let indent = "  ".repeat(*d as usize);
                    let chevron = match fold { code_core::debug::Fold::Closed => "▸", code_core::debug::Fold::Open => "▾", code_core::debug::Fold::Loading => "…", code_core::debug::Fold::Leaf => " " };
                    let lead = match source { VarSource::Evaluated if *d == 0 => "› ", VarSource::Watch(_) if *d == 0 => "◉ ", _ => "" };
                    let error = kind.as_deref() == Some("error");
                    let head = format!(" {indent}{chevron} {lead}");
                    let mut spans: Vec<(String, Style)> = vec![(head, style(p.dim, rbg))];
                    if value.is_empty() && kind.is_none() {
                        spans.push((name.clone(), style(p.fg, rbg).add_modifier(Modifier::BOLD)));
                    } else {
                        spans.push((name.clone(), style(p.accent, rbg)));
                        spans.push((" = ".into(), style(p.dim, rbg)));
                        if let Some(k) = kind.as_deref().filter(|k| !error && !k.is_empty()) { spans.push((format!("{{{k}}} "), style(p.dim, rbg))) }
                        spans.push((value.clone(), style(if error { p.readable_on(p.error, rbg) } else { p.fg }, rbg)));
                    }
                    let mut cx = r.x;
                    for (text, st) in spans {
                        if cx >= r.right() { break }
                        let w = unicode_width::UnicodeWidthStr::width(text.as_str()) as u16;
                        line(buf, Rect::new(cx, r.y, r.right() - cx, 1), &text, st);
                        cx = cx.saturating_add(w);
                    }
                }
                PaneRow::Console { kind, text } => {
                    let (lead, fg) = match kind {
                        code_core::debug::ConsoleKind::Input => ("› ", p.accent),
                        code_core::debug::ConsoleKind::Error => ("! ", p.readable_on(p.error, rbg)),
                        code_core::debug::ConsoleKind::Info => ("· ", p.dim),
                        _ => ("  ", p.fg),
                    };
                    line(buf, r, &format!(" {lead}{text}"), style(fg, rbg));
                }
                PaneRow::Breakpoint { place, code, text, enabled, .. } => {
                    line(buf, r, &format!(" {} {place}", if *enabled { "●" } else { "○" }), style(if *enabled { p.fg } else { p.dim }, rbg));
                    // Its code dimmed, then what it does besides stopping.
                    let mut x = r.x + 3 + unicode_width::UnicodeWidthStr::width(place.as_str()) as u16 + 2;
                    for (part, fg) in [(code.as_str(), p.dim), (text.as_str(), p.accent)] {
                        if part.is_empty() || x >= r.right() { continue }
                        line(buf, Rect::new(x, r.y, r.right() - x, 1), part, style(fg, rbg));
                        x = x.saturating_add(unicode_width::UnicodeWidthStr::width(part) as u16 + 2);
                    }
                    if *enabled && let Some(cell) = buf.cell_mut((r.x + 1, r.y)) { cell.set_fg(color(p.error)); }
                }
                PaneRow::Note(text) => line(buf, r, &format!(" {text}"), style(p.dim, rbg)),
            }
            g.rows.push((r, i, depth));
        }
        geometry.debug_pane = g;
        None
    }
}
