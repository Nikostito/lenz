//! Shared terminal sessions, input and immutable visible cell projections.
mod input;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod model;
mod worker;
pub(crate) use input::MAX_PASTE;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use input::{encode_key, encode_paste, quote_paths};
pub use worker::Process;

use crate::keymap::KeyPress;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(pub u64);

/// A terminal's default text and background and its 16 ANSI colours, all from the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub fg: u32,
    pub bg: u32,
    pub ansi: [u32; 16],
}
impl Colors {
    pub fn of(palette: &lenz_content::theme::Palette) -> Self {
        Self { fg: palette.fg, bg: palette.bg, ansi: palette.terminal }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Press(u8),
    Release(u8),
    Move(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Show,
    Hide,
    New,
    Restart,
    Focus(bool),
    Activate(Id),
    Rename { id: Id, label: String },
    Next {
        backwards: bool,
    },
    Close,
    Stop,
    Confirm {
        ticket: u64,
        accept: bool,
    },
    Key(KeyPress),
    /// The theme changed: redraw with its colours.
    Colors(Colors),
    Text(String),
    Paste(String),
    Paths(Vec<PathBuf>),
    Resize {
        columns: usize,
        rows: usize,
    },
    Scroll {
        lines: i32,
        local: bool,
    },
    ScrollTo {
        top: bool,
    },
    Select {
        row: usize,
        column: usize,
        extend: bool,
    },
    Copy,
    Find,
    FindClose,
    Search { query: String, backwards: bool, advance: bool },
    Mouse {
        row: usize,
        column: usize,
        kind: MouseKind,
        ctrl: bool,
        alt: bool,
        shift: bool,
        /// For a press: 2 selects the word under it and 3 its line, when the program does not take the mouse.
        clicks: u8,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub dim: bool,
    pub selected: bool,
    pub search_match: bool,
    pub wide_spacer: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub columns: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
    pub scrollback: usize,
    /// Query and result; None means output/resize invalidated its coordinates.
    pub search: Option<(String, Option<bool>)>,
}

/// A program a terminal tab runs directly in its PTY instead of an interactive shell. No shell parses it, so
/// arguments reach the program literally. `env` is added on top of the inherited environment and Lenz's terminal
/// variables (`TERM`, `COLORTERM`, `TERM_PROGRAM`), so it can override them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
    pub label: String,
}

/// How a terminal's process ended: its exit status, or the signal that terminated it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}
impl Exit {
    pub fn success(&self) -> bool {
        self.code == Some(0) && self.signal.is_none()
    }
}
impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.code, self.signal) {
            (_, Some(signal)) => {
                let name = match signal {
                    1 => " (SIGHUP)",
                    2 => " (SIGINT)",
                    3 => " (SIGQUIT)",
                    6 => " (SIGABRT)",
                    9 => " (SIGKILL)",
                    11 => " (SIGSEGV)",
                    13 => " (SIGPIPE)",
                    15 => " (SIGTERM)",
                    _ => "",
                };
                write!(f, "Terminated by signal {signal}{name}")
            }
            (Some(code), None) => write!(f, "Exited with status {code}"),
            (None, None) => f.write_str("Exited"),
        }
    }
}

pub struct Tab {
    pub(crate) id: Id,
    pub(crate) generation: u64,
    pub(crate) label: String,
    pub(crate) cwd: PathBuf,
    pub(crate) running: bool,
    pub(crate) starting: bool,
    pub(crate) status: String,
    pub(crate) error: Option<String>,
    pub(crate) frame: Option<Arc<Frame>>,
    /// What the tab runs instead of the user's shell; Restart reruns it.
    pub(crate) program: Option<Program>,
    /// The key `Session::run_in_terminal` reuses this tab for.
    pub(crate) reuse: Option<String>,
    pub(crate) exit: Option<Exit>,
}
impl Tab {
    /// A new tab that has not started: a shell unless a program is set.
    pub(crate) fn new(id: Id, label: String, cwd: PathBuf) -> Self {
        Tab { id, generation: 0, label, cwd, running: false, starting: false, status: String::new(), error: None, frame: None, program: None, reuse: None, exit: None }
    }
    pub fn id(&self) -> Id {
        self.id
    }
    /// Each start or restart has a new generation, so a caller can tell its run from a later one.
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// The program this tab runs instead of a shell.
    pub fn program(&self) -> Option<&Program> {
        self.program.as_ref()
    }
    /// The key this tab is reused for by `Session::run_in_terminal`.
    pub fn reuse(&self) -> Option<&str> {
        self.reuse.as_deref()
    }
    /// How this generation's process ended: None while it starts or runs, and after a failed start. A Stop
    /// records the signal that ended it once cleanup finishes.
    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn starting(&self) -> bool {
        self.starting
    }
    pub fn status(&self) -> &str {
        &self.status
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        self.frame.as_ref()
    }
}

/// A confirmation the panel asks for: both adapters show its title, text and accept label.
pub struct Prompt {
    pub ticket: u64,
    pub title: &'static str,
    pub text: String,
    /// The accepting button's label; the other button cancels.
    pub accept: &'static str,
}
#[derive(Default)]
pub struct State {
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: Option<Id>,
    pub(crate) shown: bool,
    pub(crate) focused: bool,
    pub(crate) prompt: Option<Prompt>,
    pub(crate) find: Option<String>,
    pub(crate) find_cursor: lenz_content::field_edit::Cursor,
}
impl State {
    pub fn find_cursor(&self) -> lenz_content::field_edit::Cursor { self.find_cursor }
    pub fn shown(&self) -> bool {
        self.shown
    }
    pub fn focused(&self) -> bool {
        self.focused && self.shown
    }
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }
    pub fn active(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| Some(t.id) == self.active)
    }
    pub fn find(&self) -> Option<&str> { self.find.as_deref() }
    pub fn find_status(&self) -> &'static str {
        match self.find() {
            None | Some("") => "Enter text",
            Some(query) => match self.active().and_then(|t| t.frame()).and_then(|f| f.search.as_ref()).filter(|(q,_)| q == query) {
                Some((_,Some(true))) => "Match",
                Some((_,Some(false))) => "No matches",
                Some((_,None)) => "Output changed · Enter searches",
                None => "Searching…",
            }
        }
    }
    /// A bounded, horizontally revealed find row for either adapter.
    pub fn find_label(&self, columns: usize, marked: &str) -> Option<String> {
        let query = self.find()?;
        let status = self.find_status();
        let help = if columns > 64 { format!("  {status} · Enter/Shift+Enter · Esc") } else { format!("  {status}") };
        let room = columns.saturating_sub(7 + lenz_content::wrap::width(&help));
        let value = format!("{query}{marked}");
        let mut used = 0;
        let tail = value.char_indices().rev().take_while(|(_,c)| {
            used += lenz_content::wrap::width(&c.to_string()); used <= room
        }).last().map_or(value.len(), |(at,_)| at);
        Some(format!("Find: {}▏{help}", value.get(tail..).unwrap_or_default()))
    }
    pub fn prompt(&self) -> Option<&Prompt> {
        self.prompt.as_ref()
    }
}
