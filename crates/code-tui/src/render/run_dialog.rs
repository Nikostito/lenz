//! The Run/Debug Configurations dialog's cells; its keys and clicks are in `crate::run_dialog`.
use super::*;
use crate::app::Modal;
use crate::run_dialog::{RunFocus, RunGeometry, Tool};
use code_core::run_config::Kind;
use code_core::session::{DialogButton, FieldInput};
use lenz_content::field_edit::Cursor;

impl App {
    pub(super) fn draw_run_dialog(&mut self, frame: &mut ratatui::Frame, geometry: &mut Geometry, p: &Palette) {
        let Some(Modal { kind: Prompt::RunDialog { focus, adding }, editors, .. }) = self.modal.as_ref() else { return };
        let (focus, adding, cursor) = (*focus, *adding, editors[0]);
        let Some(d) = self.session.state().run_dialog() else { return };
        let screen = frame.area();
        let area = centered(screen, screen.width.saturating_sub(2).min(120), screen.height.saturating_sub(2).min(34));
        geometry.modal = area;
        let mut g = RunGeometry::default();
        if area.is_empty() { geometry.run_dialog = g; return }
        lenz_terminal_ui::frame::dialog(frame.buffer_mut(), area, "Run/Debug Configurations", p);
        let content = inner(area);
        if content.height < 3 || content.width < 8 { geometry.run_dialog = g; return }
        let buf = frame.buffer_mut();
        // Footer: the buttons on the last row; above them the status and what the configuration runs.
        let footer = Rect::new(content.x, content.bottom() - 1, content.width, 1);
        let mut x = footer.right();
        for b in DialogButton::ALL.iter().rev() {
            let key = match b { DialogButton::Run => " Alt+R", DialogButton::Debug => " Alt+D", DialogButton::Apply => " Alt+A", DialogButton::Ok => " Enter", DialogButton::Cancel => " Esc" };
            let label = if content.width >= 90 { format!("[{}{key}]", b.label()) } else { format!("[{}]", b.label()) };
            let w = unicode_width::UnicodeWidthStr::width(label.as_str()) as u16;
            if x < footer.x + w { break }
            x -= w;
            let r = Rect::new(x, footer.y, w, 1);
            let usable = d.disabled(*b).is_none() || *b == DialogButton::Apply && d.changed();
            let st = if *b == DialogButton::Ok && usable { style(p.fg, p.selected_bg).add_modifier(Modifier::BOLD) } else { style(if usable { p.fg } else { p.dim }, p.status_bg) };
            line(buf, r, &label, st);
            g.buttons.push((r, *b));
            x = x.saturating_sub(1);
        }
        let mut lx = footer.x;
        for (label, tool) in [("[Import from RubyMine Alt+I]", Tool::Import), ("[Open .lenz/run.toml Alt+O]", Tool::File)] {
            let w = label.chars().count() as u16;
            if lx + w + 1 > x { break }
            line(buf, Rect::new(lx, footer.y, w, 1), label, style(p.accent, p.status_bg));
            g.tools.push((Rect::new(lx, footer.y, w, 1), tool));
            lx += w + 1;
        }
        let body = Rect::new(content.x, content.y, content.width, content.height.saturating_sub(3));
        let status_y = content.bottom().saturating_sub(2);
        let status = d.error.clone().map(|e| (e, true)).or_else(|| d.notice.clone().map(|n| (n, false)))
            .or_else(|| d.fields().into_iter().find(|f| f.error.is_some() && focus == RunFocus::Field(f.id)).map(|f| (f.error.unwrap_or_default().to_owned(), true)));
        if let Some((text, error)) = status {
            line(buf, Rect::new(content.x, status_y, content.width, 1), &text, style(if error { p.readable_on(p.error, p.status_bg) } else { p.fg }, p.status_bg));
        }
        if let Some(cmd) = d.command_line() && content.height > 4 {
            line(buf, Rect::new(content.x, status_y.saturating_sub(1), content.width, 1), &format!("Runs: {cmd}"), style(p.dim, p.status_bg));
        }
        let body = Rect::new(body.x, body.y, body.width, body.height.saturating_sub(1));
        // The tree beside the fields; stacked above them when narrow.
        let narrow = content.width < 64;
        let (tree_area, fields_area) = if narrow {
            let th = (body.height / 3).max(2).min(body.height);
            (Rect::new(body.x, body.y, body.width, th), Rect::new(body.x, body.y + th, body.width, body.height - th))
        } else {
            let tw = (body.width * 3 / 10).clamp(20, 34).min(body.width);
            (Rect::new(body.x, body.y, tw, body.height), Rect::new(body.x + tw + 1, body.y, body.width.saturating_sub(tw + 1), body.height))
        };
        // Tools, then the tree.
        let mut tx = tree_area.x;
        for (label, tool) in [("[+]", Tool::Add), ("[-]", Tool::Remove), ("[Copy]", Tool::Copy)] {
            let w = label.chars().count() as u16;
            if tx + w > tree_area.right() || tree_area.height == 0 { break }
            let usable = tool == Tool::Add || d.selected().is_some();
            line(buf, Rect::new(tx, tree_area.y, w, 1), label, style(if usable { p.fg } else { p.dim }, p.status_bg));
            g.tools.push((Rect::new(tx, tree_area.y, w, 1), tool));
            tx += w + 1;
        }
        let list = Rect::new(tree_area.x, tree_area.y.saturating_add(1), tree_area.width, tree_area.height.saturating_sub(1));
        fill(buf, list, style(p.fg, p.bg));
        let rows = d.tree();
        let at = rows.iter().position(|r| r.entry.is_some() && r.entry == d.selected()).unwrap_or(0);
        let first = at.saturating_sub((list.height as usize).saturating_sub(1));
        for (i, r) in rows.iter().enumerate().skip(first).take(list.height as usize) {
            let y = list.y + (i - first) as u16;
            let selected = r.entry.is_some() && r.entry == d.selected();
            let bg = if selected { if focus == RunFocus::Tree { p.selected_bg } else { p.status_bg } } else { p.bg };
            let mut label = format!("{}{}", "  ".repeat(r.depth as usize), r.label);
            if r.changed { label.push_str(" *") }
            if r.found { label.push_str(" · detected") }
            let st = if r.depth == 0 { style(p.fg, bg).add_modifier(Modifier::BOLD) } else { style(if r.found { p.dim } else { p.fg }, bg) };
            let rr = Rect::new(list.x, y, list.width, 1);
            fill(buf, rr, style(p.fg, bg));
            line(buf, rr, &label, st);
            g.tree.push((rr, r.entry));
        }
        if rows.is_empty() && list.height > 0 { line(buf, list, "No configurations: Insert adds one", style(p.dim, p.bg)); }
        // The fields: a heading, then one row each, scrolled to keep the focused one in view.
        if let Some(kind) = d.kind() && fields_area.height > 0 {
            line(frame.buffer_mut(), Rect::new(fields_area.x, fields_area.y, fields_area.width, 1), &format!("{} configuration", kind.label()), style(p.fg, p.status_bg).add_modifier(Modifier::BOLD));
        }
        let rows_area = Rect::new(fields_area.x, fields_area.y.saturating_add(1), fields_area.width, fields_area.height.saturating_sub(1));
        let fields = d.fields();
        let label_w = (fields.iter().map(|f| f.label.chars().count()).max().unwrap_or(0) as u16 + 2).min(rows_area.width / 2);
        let focused = fields.iter().position(|f| focus == RunFocus::Field(f.id)).unwrap_or(0);
        let first = focused.saturating_sub((rows_area.height as usize).saturating_sub(1));
        for (i, f) in fields.iter().enumerate().skip(first).take(rows_area.height as usize) {
            let y = rows_area.y + (i - first) as u16;
            let is_focused = focus == RunFocus::Field(f.id);
            let label_st = style(if f.error.is_some() { p.readable_on(p.error, p.status_bg) } else { p.fg }, p.status_bg);
            line(frame.buffer_mut(), Rect::new(rows_area.x, y, label_w, 1), &format!("{}:", f.label), if is_focused { label_st.add_modifier(Modifier::BOLD) } else { label_st });
            let choice = matches!(f.input, FieldInput::Choice(_));
            let fw = rows_area.width.saturating_sub(label_w + if choice { 2 } else { 0 });
            let field = Rect::new(rows_area.x + label_w, y, fw, 1);
            fill(frame.buffer_mut(), field, style(p.fg, p.bg));
            if f.value.is_empty() && !is_focused {
                line(frame.buffer_mut(), field, f.placeholder, style(p.dim, p.bg));
            } else {
                let cursor = if is_focused { cursor.unwrap_or_else(|| Cursor::at(None, false, &f.value)) } else { Cursor::at(Some(0), false, &f.value) };
                lenz_terminal_ui::paint(frame, lenz_terminal_ui::Field { text: &f.value, cursor, area: field, active: is_focused }, style(p.fg, p.bg).add_modifier(if is_focused { Modifier::UNDERLINED } else { Modifier::empty() }), style(p.fg, p.selected_bg));
            }
            let choice_rect = choice.then(|| Rect::new(field.right() + 1, y, 1, 1));
            if let Some(c) = choice_rect { line(frame.buffer_mut(), c, "▾", style(p.accent, p.status_bg)) }
            g.fields.push((field, f.id, choice_rect));
        }
        // The kind menu of + over the tree.
        if let Some(at) = adding {
            let buf = frame.buffer_mut();
            let w = Kind::ALL.iter().map(|k| k.label().len()).max().unwrap_or(0) as u16 + 4;
            let menu = Rect::new(tree_area.x, tree_area.y.saturating_add(1), w.min(content.width), (Kind::ALL.len() as u16).min(content.height.saturating_sub(2)));
            fill(buf, menu, style(p.fg, p.status_bg));
            for (i, k) in Kind::ALL.iter().enumerate().take(menu.height as usize) {
                let r = Rect::new(menu.x, menu.y + i as u16, menu.width, 1);
                let bg = if i == at { p.selected_bg } else { p.status_bg };
                fill(buf, r, style(p.fg, bg));
                line(buf, r, &format!(" {}", k.label()), style(p.fg, bg));
                g.kinds.push((r, *k));
            }
        }
        geometry.run_dialog = g;
    }
}
