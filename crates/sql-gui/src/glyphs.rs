//! The glyphs Lenz SQL draws in its toolbar, results pane, dialogs and Database panel: codicons, from an installed
//! Nerd Font (which carries them at the same code points) or else from the Codicons font compiled in
//! (`assets/fonts/codicon.ttf`, CC BY 4.0), registered the first time a window asks for it. Every icon therefore
//! draws, with or without a Nerd Font.
use gpui::Font;

/// The embedded font's family name.
const CODICON: &str = "codicon";
static CODICON_TTF: &[u8] = include_bytes!("../../../assets/fonts/codicon.ttf");

/// The font to draw codicons in: an installed Nerd Font, else the embedded Codicons, registered once per process.
pub(crate) fn font(text_system: &gpui::TextSystem) -> Font {
    if let Some(nerd) = code_gui::icons::nerd_font(&text_system.all_font_names()) { return nerd; }
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| { let _ = text_system.add_fonts(vec![std::borrow::Cow::Borrowed(CODICON_TTF)]); });
    gpui::font(CODICON)
}

// Codicons by name (https://microsoft.github.io/vscode-codicons/dist/codicon.html).
pub(crate) const PLAY: char = '\u{eb2c}';
pub(crate) const RUN_ALL: char = '\u{eb9e}';
pub(crate) const STOP: char = '\u{ead7}';
pub(crate) const TABLE: char = '\u{ebb7}';
pub(crate) const GRAPH: char = '\u{eb03}';
pub(crate) const GRAPH_LINE: char = '\u{ebe2}';
pub(crate) const GRAPH_SCATTER: char = '\u{ebe3}';
pub(crate) const GRAPH_LEFT: char = '\u{ebad}';
pub(crate) const EXPORT: char = '\u{ebac}';
pub(crate) const LAYOUT_SIDEBAR_RIGHT: char = '\u{ebf1}';
pub(crate) const MENU: char = '\u{eb94}';
pub(crate) const PASS: char = '\u{eba4}';
pub(crate) const ERROR: char = '\u{ea87}';
pub(crate) const CIRCLE_SLASH: char = '\u{eabd}';
pub(crate) const LOADING: char = '\u{eb19}';
pub(crate) const FILTER: char = '\u{eaf1}';
pub(crate) const SCREEN_FULL: char = '\u{eb4c}';
pub(crate) const SCREEN_NORMAL: char = '\u{eb4d}';
pub(crate) const CHECK: char = '\u{eab2}';
pub(crate) const DISCARD: char = '\u{eae2}';
pub(crate) const CLOSE: char = '\u{ea76}';
pub(crate) const REFRESH: char = '\u{eb37}';
pub(crate) const COLLAPSE_ALL: char = '\u{eac5}';
pub(crate) const SEARCH: char = '\u{ea6d}';
pub(crate) const ADD: char = '\u{ea60}';
pub(crate) const KEY: char = '\u{eb11}';
pub(crate) const LINK: char = '\u{eb15}';
pub(crate) const EYE: char = '\u{ea70}';
pub(crate) const UNLOCK: char = '\u{eb74}';
