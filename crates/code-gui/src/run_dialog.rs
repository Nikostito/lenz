//! The Run/Debug Configurations dialog: the core's [`code_core::session::RunDialog`] drawn as RubyMine draws it, a
//! tree of configurations by kind with its +, − and copy tools on the left, the selected one's labelled fields on the
//! right, and Run, Debug, Cancel, Apply and OK. The caret of the focused field is the only state kept here.
use super::*;
use code_core::run_config::Kind;
use code_core::session::{DialogButton, DialogCommand, FieldId, FieldInput, FieldView, TreeRow};
use lenz_content::field_edit::Cursor;

/// What has the keys in the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunFocus {
    Tree,
    Field(FieldId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Add,
    Remove,
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    Import,
    OpenFile,
}

pub(super) struct FieldSlot {
    pub view: FieldView,
    pub label_y: f32,
    pub field: Bounds<Pixels>,
    /// The ▾ of a choice field.
    pub choice: Option<Bounds<Pixels>>,
}

pub(super) struct RunDialogLayout {
    pub bounds: Bounds<Pixels>,
    tree_pane: Bounds<Pixels>,
    pub tree: Vec<(Bounds<Pixels>, TreeRow, bool)>,
    pub tools: Vec<(Bounds<Pixels>, Tool, bool)>,
    pub fields: Vec<FieldSlot>,
    pub buttons: Vec<(Bounds<Pixels>, DialogButton, Option<String>)>,
    pub links: Vec<(Bounds<Pixels>, Link)>,
    pub kinds: Vec<(Bounds<Pixels>, Kind)>,
    heading: Option<(f32, f32, String)>,
    command_line: Option<(f32, f32, String)>,
    status: Option<(f32, f32, String, bool)>,
    focus: RunFocus,
    cursor: Cursor,
    adding: Option<usize>,
    char_w: f32,
    pad: f32,
    label_w: f32,
    /// Fields above and below the shown ones.
    pub hidden: (usize, usize),
}

fn tool_label(tool: Tool) -> &'static str {
    match tool { Tool::Add => "+", Tool::Remove => "-", Tool::Copy => "Copy" }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds { origin: gpui::point(px(x), px(y)), size: gpui::size(px(w.max(0.0)), px(h.max(0.0))) }
}

fn bx(b: &Bounds<Pixels>) -> (f32, f32, f32, f32) {
    (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height))
}

impl ReaderView {
    /// Open or close the dialog with the core's.
    pub(super) fn sync_run_dialog(&mut self) {
        let open = self.session.state().run_dialog().is_some();
        match (open, &self.modal) {
            (true, None) => {
                let focus = if self.session.state().run_dialog().is_some_and(|d| d.selected().is_some()) { RunFocus::Field(FieldId::Name) } else { RunFocus::Tree };
                let cursor = self.run_field_cursor(focus, true);
                self.modal = Some(Modal::RunDialog { focus, cursor, adding: None, scroll: 0 });
            }
            (false, Some(Modal::RunDialog { .. })) => self.modal = None,
            _ => {}
        }
    }

    fn run_field_value(&self, id: FieldId) -> String {
        self.session.state().run_dialog().and_then(|d| d.fields().into_iter().find(|f| f.id == id)).map(|f| f.value).unwrap_or_default()
    }

    fn run_field_cursor(&self, focus: RunFocus, selected: bool) -> Cursor {
        match focus {
            RunFocus::Field(id) => Cursor::at(None, selected, &self.run_field_value(id)),
            RunFocus::Tree => Cursor::default(),
        }
    }

    /// The tab order: the tree, then the fields.
    fn run_focus_order(&self) -> Vec<RunFocus> {
        let mut order = vec![RunFocus::Tree];
        if let Some(d) = self.session.state().run_dialog() { order.extend(d.fields().into_iter().map(|f| RunFocus::Field(f.id))) }
        order
    }

    pub(super) fn run_dialog_layout(&self) -> Option<RunDialogLayout> {
        let Some(Modal::RunDialog { focus, cursor, adding, scroll }) = self.modal.clone() else { return None };
        let d = self.session.state().run_dialog()?;
        let lh = line_h();
        let cw = self.char_w.max(1.0);
        let w = (self.width - 24.0).clamp(0.0, 1040.0);
        let h = (self.height - 24.0).clamp(0.0, 660.0);
        let (x, y) = ((self.width - w) / 2.0, (self.height - h) / 2.0);
        let pad = (if h < 320.0 { 6.0_f32 } else { 14.0 }).min(w / 8.0);
        let bounds = rect(x, y, w, h);
        let fit = |r: Bounds<Pixels>| {
            let (rx, ry, rw, rh) = bx(&r);
            let left = rx.clamp(x, x + w); let top = ry.clamp(y, y + h);
            rect(left, top, (rx + rw).clamp(left, x + w) - left, (ry + rh).clamp(top, y + h) - top)
        };
        // Footer: the buttons at the right, the links at the left where they fit.
        let button_h = lh + 10.0;
        let footer_y = y + h - pad - button_h;
        let mut buttons = Vec::new();
        let mut right = x + w - pad;
        for b in DialogButton::ALL.iter().rev() {
            let bw = (b.label().len() as f32 + 4.0) * cw;
            right -= bw;
            buttons.push((fit(rect(right, footer_y, bw, button_h)), *b, d.disabled(*b)));
            right -= 8.0;
        }
        buttons.reverse();
        let mut links = Vec::new();
        let mut left = x + pad;
        for (label, link) in [("Import from RubyMine…", Link::Import), ("Open .lenz/run.toml", Link::OpenFile)] {
            let lw = (label.len() as f32 + 1.0) * cw;
            if left + lw > right - 8.0 { break }
            links.push((rect(left, footer_y + (button_h - lh) / 2.0, lw, lh), link));
            left += lw + 2.0 * cw;
        }
        // The tree pane, with its tools above it.
        let body_y = y + pad + lh + 10.0;
        let body_h = (footer_y - 10.0 - body_y).max(0.0);
        let tree_w = if w < 520.0 { (w * 0.36).max(0.0) } else { (w * 0.28).clamp(180.0, 300.0) };
        let tool_h = lh + 6.0;
        let mut tx = x + pad;
        let tools = [Tool::Add, Tool::Remove, Tool::Copy].iter().map(|t| {
            let enabled = *t == Tool::Add || d.selected().is_some();
            let tw = (tool_label(*t).chars().count() as f32 + 2.0) * cw;
            let b = fit(rect(tx, body_y, tw.max(tool_h), tool_h));
            tx += tw.max(tool_h) + 4.0;
            (b, *t, enabled)
        }).collect();
        let tree_pane = fit(rect(x + pad, body_y + tool_h + 6.0, tree_w - pad, body_h - tool_h - 6.0));
        let (_, ty, _, th) = bx(&tree_pane);
        let row_h = lh + 4.0;
        let rows = d.tree();
        let fits = ((th / row_h).floor() as usize).max(1);
        let at = rows.iter().position(|r| r.entry.is_some() && r.entry == d.selected()).unwrap_or(0);
        let first = at.saturating_sub(fits.saturating_sub(1));
        let tree = rows.into_iter().enumerate().skip(first).take(fits).map(|(i, r)| {
            let selected = r.entry.is_some() && r.entry == d.selected();
            (rect(f32::from(tree_pane.origin.x), ty + (i - first) as f32 * row_h, tree_w - pad, row_h), r, selected)
        }).collect();
        // The fields, scrolled to keep the focused one in view.
        let fx = x + tree_w + pad;
        let fw = (x + w - pad - fx).max(0.0);
        let label_w = (fw * 0.32).clamp(0.0, 190.0);
        let heading = d.kind().map(|k| (fx, body_y, format!("{} configuration", k.label())));
        let mut views = d.fields();
        let field_h = lh + 8.0;
        let fields_top = body_y + lh + 10.0;
        let reserve = 2.0 * lh + 12.0;
        let fields_h = (footer_y - 10.0 - reserve - fields_top).max(0.0);
        let row = |v: &FieldView| field_h + 6.0 + if v.error.is_some() { lh } else { 0.0 };
        let focused = views.iter().position(|v| focus == RunFocus::Field(v.id)).unwrap_or(0);
        let mut first = scroll.min(focused).min(views.len().saturating_sub(1));
        while first < focused && views[first..=focused].iter().map(row).sum::<f32>() > fields_h { first += 1 }
        let mut fields = Vec::new();
        let mut fy = fields_top;
        let mut shown_to = first;
        for v in views.drain(..).skip(first) {
            if fy + row(&v) > fields_top + fields_h + 0.5 && !fields.is_empty() { break }
            let field = fit(rect(fx + label_w, fy, fw - label_w, field_h));
            let choice = matches!(v.input, FieldInput::Choice(_)).then(|| fit(rect(fx + fw - field_h, fy, field_h, field_h)));
            fy += row(&v);
            fields.push(FieldSlot { label_y: f32::from(field.origin.y) + 4.0, field, choice, view: v });
            shown_to += 1;
        }
        let total = d.fields().len();
        let command_line = d.command_line().map(|c| (fx, fy.min(footer_y - 10.0 - reserve) + 4.0, format!("Runs: {c}")));
        let status = d.error.clone().map(|e| (e, true)).or_else(|| d.notice.clone().map(|n| (n, false)))
            .map(|(t, e)| (fx, footer_y - 6.0 - lh, t, e));
        let kinds = match adding {
            Some(_) => Kind::ALL.iter().enumerate().map(|(i, k)| (fit(rect(x + pad, body_y + tool_h + 2.0 + i as f32 * row_h, (tree_w - pad).max(22.0 * cw), row_h)), *k)).collect(),
            None => Vec::new(),
        };
        Some(RunDialogLayout {
            bounds, tree_pane, tree, tools, fields, buttons, links, kinds, heading, command_line, status, focus, cursor, adding,
            char_w: cw, pad, label_w, hidden: (first, total.saturating_sub(shown_to)),
        })
    }

    fn run_dialog(&mut self, command: DialogCommand, cx: &mut Context<Self>) {
        self.dispatch(Command::RunDialog(command), cx);
    }

    /// Move the keys to `focus`, its text selected.
    fn run_focus(&mut self, focus: RunFocus) {
        let cursor = self.run_field_cursor(focus, true);
        if let Some(Modal::RunDialog { focus: f, cursor: c, .. }) = &mut self.modal { *f = focus; *c = cursor; }
    }

    /// Keys for the dialog: true when they were its.
    pub(super) fn run_dialog_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(Modal::RunDialog { focus, adding, .. }) = self.modal.clone() else { return false };
        let k = &ev.keystroke;
        let key = k.key.as_str();
        let ctrl = k.modifiers.control || k.modifiers.platform;
        // The kind menu of +: arrows choose, Enter adds, Escape closes it.
        if let Some(at) = adding {
            let set = |v: &mut Self, at: Option<usize>| if let Some(Modal::RunDialog { adding, .. }) = &mut v.modal { *adding = at };
            match key {
                "up" => set(self, Some(at.saturating_sub(1))),
                "down" => set(self, Some((at + 1).min(Kind::ALL.len() - 1))),
                "enter" => { set(self, None); self.run_dialog(DialogCommand::Add(Kind::ALL[at]), cx); self.run_focus(RunFocus::Field(FieldId::Name)); }
                "escape" => set(self, None),
                _ => {}
            }
            cx.notify();
            return true;
        }
        match key {
            "escape" => { self.run_dialog(DialogCommand::Press(DialogButton::Cancel), cx); return true }
            "enter" if !ev.is_held => { self.run_dialog(DialogCommand::Press(DialogButton::Ok), cx); return true }
            "tab" => {
                let order = self.run_focus_order();
                let i = order.iter().position(|f| *f == focus).unwrap_or(0);
                let next = if k.modifiers.shift { (i + order.len() - 1) % order.len() } else { (i + 1) % order.len() };
                self.run_focus(order[next]);
                cx.notify();
                return true;
            }
            "insert" if k.modifiers.alt => { if let Some(Modal::RunDialog { adding, .. }) = &mut self.modal { *adding = Some(0) } cx.notify(); return true }
            "n" if ctrl => { if let Some(Modal::RunDialog { adding, .. }) = &mut self.modal { *adding = Some(0) } cx.notify(); return true }
            "d" if ctrl => { self.run_dialog(DialogCommand::Copy, cx); self.run_focus(RunFocus::Field(FieldId::Name)); return true }
            _ => {}
        }
        match focus {
            RunFocus::Tree => {
                let Some(d) = self.session.state().run_dialog() else { return true };
                let entries: Vec<usize> = d.tree().into_iter().filter_map(|r| r.entry).collect();
                let at = entries.iter().position(|e| Some(*e) == d.selected());
                match key {
                    "up" | "down" => {
                        let next = match (at, key) {
                            (Some(a), "up") => a.saturating_sub(1),
                            (Some(a), _) => (a + 1).min(entries.len().saturating_sub(1)),
                            (None, _) => 0,
                        };
                        if let Some(&e) = entries.get(next) { self.run_dialog(DialogCommand::Select(e), cx) }
                    }
                    "delete" | "backspace" => self.run_dialog(DialogCommand::Remove, cx),
                    _ => {}
                }
            }
            RunFocus::Field(id) => {
                let choice = self.session.state().run_dialog().and_then(|d| d.fields().into_iter().find(|f| f.id == id)).is_some_and(|f| matches!(f.input, FieldInput::Choice(_)));
                if choice && k.modifiers.alt && (key == "down" || key == "up") {
                    self.run_dialog(DialogCommand::Cycle(id, key == "down"), cx);
                    self.run_focus(focus);
                    return true;
                }
                if key == "up" || key == "down" {
                    let order = self.run_focus_order();
                    let i = order.iter().position(|f| *f == focus).unwrap_or(0);
                    let next = if key == "up" { i.saturating_sub(1).max(1) } else { (i + 1).min(order.len() - 1) };
                    self.run_focus(order[next]);
                    cx.notify();
                    return true;
                }
                // Text goes through the popup field path (keys and the platform's text input alike).
            }
        }
        cx.notify();
        true
    }

    /// A click in the dialog: true when it was there.
    pub(super) fn run_dialog_click(&mut self, point: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.run_dialog_layout() else { return false };
        if l.adding.is_some() {
            let hit = l.kinds.iter().find(|(b, _)| b.contains(&point)).map(|(_, k)| *k);
            if let Some(Modal::RunDialog { adding, .. }) = &mut self.modal { *adding = None }
            if let Some(kind) = hit { self.run_dialog(DialogCommand::Add(kind), cx); self.run_focus(RunFocus::Field(FieldId::Name)); }
            cx.notify();
            return true;
        }
        if let Some((_, b, disabled)) = l.buttons.iter().find(|(b, _, _)| b.contains(&point)) {
            if disabled.is_none() || *b == DialogButton::Apply { self.run_dialog(DialogCommand::Press(*b), cx) }
            return true;
        }
        if let Some((_, link)) = l.links.iter().find(|(b, _)| b.contains(&point)) {
            self.run_dialog(match link { Link::Import => DialogCommand::ImportRubyMine, Link::OpenFile => DialogCommand::OpenFile }, cx);
            return true;
        }
        if let Some((_, tool, enabled)) = l.tools.iter().find(|(b, _, _)| b.contains(&point)) {
            match (tool, enabled) {
                (Tool::Add, _) => if let Some(Modal::RunDialog { adding, .. }) = &mut self.modal { *adding = Some(0) },
                (Tool::Remove, true) => self.run_dialog(DialogCommand::Remove, cx),
                (Tool::Copy, true) => { self.run_dialog(DialogCommand::Copy, cx); self.run_focus(RunFocus::Field(FieldId::Name)) }
                _ => {}
            }
            cx.notify();
            return true;
        }
        if let Some((_, row, _)) = l.tree.iter().find(|(b, _, _)| b.contains(&point)) {
            if let Some(e) = row.entry { self.run_dialog(DialogCommand::Select(e), cx) }
            self.run_focus(RunFocus::Tree);
            cx.notify();
            return true;
        }
        for slot in &l.fields {
            if slot.choice.is_some_and(|b| b.contains(&point)) {
                self.run_dialog(DialogCommand::Cycle(slot.view.id, true), cx);
                self.run_focus(RunFocus::Field(slot.view.id));
                cx.notify();
                return true;
            }
            if slot.field.contains(&point) {
                let text = slot.view.value.clone();
                let (fx, fy, fw, _) = bx(&slot.field);
                let view = lenz_gpui::field::View { text: &text, cursor: Cursor::at(None, false, &text), bounds: rect(fx + 8.0, fy + 4.0, (fw - 20.0).max(0.0), line_h()), char_w: l.char_w, active: true };
                let at = lenz_gpui::field::hit_test(view, point, window, self.metrics());
                if let Some(Modal::RunDialog { focus, cursor, .. }) = &mut self.modal {
                    *focus = RunFocus::Field(slot.view.id);
                    *cursor = Cursor { caret: Some(at), anchor: None };
                }
                cx.notify();
                return true;
            }
        }
        // Inside, nothing to do; outside, the dialog stays as RubyMine's does: Cancel closes it.
        let _ = l.bounds.contains(&point);
        true
    }
}

impl RunDialogLayout {
    pub(super) fn paint(&self, window: &mut Window, cx: &mut App, m: Metrics, p: &lenz_content::theme::Palette, x0: f32, y0: f32) {
        let o = |b: &Bounds<Pixels>| { let (x, y, w, h) = bx(b); (x0 + x, y0 + y, w, h) };
        let (x, y, w, h) = o(&self.bounds);
        let (bg, border) = p.raised();
        let lh = line_h();
        let cw = self.char_w;
        let pad = self.pad;
        let fit = |s: &str, width: f32| code_core::chrome::ellipsize(s, (width / cw).max(0.0) as usize);
        lenz_gpui::popup::surface(window, x, y, w, h, p);
        window.with_content_mask(Some(gpui::ContentMask { bounds: rect(x, y, w, h) }), |window| {
            let bold = Font { weight: gpui::FontWeight::BOLD, ..m.font.clone() };
            lenz_gpui::text(window, cx, Metrics { font: &bold, ..m }, x + pad, y + pad, &fit("Run/Debug Configurations", w - 2.0 * pad), p.fg);
            // Tools and tree.
            for (b, tool, enabled) in &self.tools {
                let (tx, ty, tw, th) = o(b);
                let hover = rect(tx, ty, tw, th).contains(&window.mouse_position());
                lenz_gpui::popup::field(window, tx, ty, tw, th, border, if hover && *enabled { p.menu_selected(bg) } else { bg });
                let label = tool_label(*tool);
                lenz_gpui::text(window, cx, m, tx + (tw - label.chars().count() as f32 * cw) / 2.0, ty + (th - lh) / 2.0, label, if *enabled { p.fg } else { p.dim });
            }
            let (px0, py0, pw, ph) = o(&self.tree_pane);
            lenz_gpui::popup::field(window, px0, py0, pw, ph, if self.focus == RunFocus::Tree { p.accent } else { border }, p.bg);
            window.with_content_mask(Some(gpui::ContentMask { bounds: rect(px0, py0, pw, ph) }), |window| {
                for (b, row, selected) in &self.tree {
                    let (rx, ry, rw, rh) = o(b);
                    if *selected { lenz_gpui::popup::row(window, rx + 1.0, ry, rw - 2.0, rh, p.menu_selected(p.bg)) }
                    let indent = 8.0 + row.depth as f32 * 2.0 * cw;
                    let mut label = row.label.clone();
                    if row.changed { label.push_str(" *") }
                    if row.found { label.push_str("  · detected") }
                    let font = if row.depth == 0 { Metrics { font: &bold, ..m } } else { m };
                    let color = if row.found { p.dim } else { p.fg };
                    lenz_gpui::text(window, cx, font, rx + indent, ry + 2.0, &fit(&label, rw - indent - 4.0), color);
                }
                if self.tree.is_empty() {
                    lenz_gpui::text(window, cx, m, px0 + 8.0, py0 + 4.0, &fit("No configurations: + adds one", pw - 12.0), p.dim);
                }
            });
            // The fields.
            if let Some((hx, hy, heading)) = &self.heading {
                lenz_gpui::text(window, cx, Metrics { font: &bold, ..m }, x0 + hx, y0 + hy, &fit(heading, x + w - pad - (x0 + hx)), p.fg);
            }
            for slot in &self.fields {
                let (fx, fy, fw, fh) = o(&slot.field);
                let focused = self.focus == RunFocus::Field(slot.view.id);
                lenz_gpui::text(window, cx, m, fx - self.label_w, y0 + slot.label_y, &fit(&format!("{}:", slot.view.label), self.label_w - 8.0), if slot.view.error.is_some() { p.readable_on(p.error, bg) } else { p.fg });
                let edge = if slot.view.error.is_some() { p.error } else if focused { p.accent } else { border };
                lenz_gpui::popup::field(window, fx, fy, fw, fh, edge, p.bg);
                let text_w = (fw - 20.0 - if slot.choice.is_some() { fh } else { 0.0 }).max(0.0);
                if slot.view.value.is_empty() && !focused {
                    lenz_gpui::text(window, cx, m, fx + 8.0, fy + 4.0, &fit(slot.view.placeholder, text_w), p.dim);
                } else {
                    let cursor = if focused { self.cursor } else { Cursor::at(Some(0), false, &slot.view.value) };
                    lenz_gpui::field::paint(lenz_gpui::field::View { text: &slot.view.value, cursor, bounds: rect(fx + 8.0, fy + 4.0, text_w, lh), char_w: cw, active: focused }, window, cx, m, p);
                }
                if let Some(c) = &slot.choice {
                    let (cx0, cy, cw0, ch) = o(c);
                    lenz_gpui::text(window, cx, m, cx0 + (cw0 - cw) / 2.0, cy + (ch - lh) / 2.0, "▾", p.fg);
                }
                if let Some(e) = slot.view.error {
                    lenz_gpui::text(window, cx, m, fx, fy + fh + 2.0, &fit(e, fw), p.readable_on(p.error, bg));
                }
            }
            if (self.hidden.0 > 0 || self.hidden.1 > 0)
                && let Some(last) = self.fields.last() {
                    let (fx, fy, fw, fh) = o(&last.field);
                    let more = format!("{} more field{} (Tab)", self.hidden.0 + self.hidden.1, if self.hidden.0 + self.hidden.1 == 1 { "" } else { "s" });
                    lenz_gpui::text(window, cx, m, fx + fw - (more.len() as f32 * cw), fy + fh + 2.0 + if last.view.error.is_some() { lh } else { 0.0 }, &more, p.dim);
                }
            if let Some((cx0, cy, line)) = &self.command_line {
                lenz_gpui::text(window, cx, m, x0 + cx0, y0 + cy, &fit(line, x + w - pad - (x0 + cx0)), p.dim);
            }
            if let Some((sx, sy, text, error)) = &self.status {
                lenz_gpui::text(window, cx, m, x0 + sx, y0 + sy, &fit(text, x + w - pad - (x0 + sx)), if *error { p.readable_on(p.error, bg) } else { p.fg });
            }
            // Footer.
            for (b, link) in &self.links {
                let (lx, ly, lw, _) = o(b);
                let label = match link { Link::Import => "Import from RubyMine…", Link::OpenFile => "Open .lenz/run.toml" };
                lenz_gpui::text(window, cx, m, lx, ly, &fit(label, lw), p.accent);
            }
            for (b, button, disabled) in &self.buttons {
                let (bx0, by, bw, bh) = o(b);
                let hover = rect(bx0, by, bw, bh).contains(&window.mouse_position());
                let primary = *button == DialogButton::Ok;
                let usable = disabled.is_none();
                lenz_gpui::popup::field(window, bx0, by, bw, bh, if primary && usable { p.accent } else { border }, if (hover || primary) && usable { p.menu_selected(bg) } else { bg });
                let label = fit(button.label(), bw - 8.0);
                lenz_gpui::text(window, cx, m, bx0 + ((bw - label.chars().count() as f32 * cw) / 2.0).max(0.0), by + ((bh - lh) / 2.0).max(0.0), &label, if usable { p.fg } else { p.dim });
            }
            // The kind menu of +.
            if let Some(at) = self.adding && let Some((first, _)) = self.kinds.first() {
                let (mx, my, mw, _) = o(first);
                let mh = self.kinds.len() as f32 * (lh + 4.0);
                lenz_gpui::popup::surface(window, mx, my, mw, mh, p);
                for (i, (b, kind)) in self.kinds.iter().enumerate() {
                    let (rx, ry, rw, rh) = o(b);
                    if i == at || rect(rx, ry, rw, rh).contains(&window.mouse_position()) { lenz_gpui::popup::row(window, rx, ry, rw, rh, p.menu_selected(bg)) }
                    lenz_gpui::text(window, cx, m, rx + 8.0, ry + 2.0, &fit(kind.label(), rw - 12.0), p.fg);
                }
            }
        });
        let _ = pad;
    }
}
