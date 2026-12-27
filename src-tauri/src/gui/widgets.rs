//! Building blocks shared by the pages: icons, the text editor (composer and one-line fields), buttons,
//! cards, chips, tooltips and number formatting.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    canvas, div, linear_color_stop, linear_gradient, prelude::*, px, rgb, svg, AnyElement, AnyView, App, AssetSource, Context, Div, FocusHandle,
    FontWeight, HighlightStyle, Keystroke, Rgba, ScrollHandle, SharedString, Stateful, StyledText, TextLayout, Window,
};

use super::theme::{Theme, FONT, MONO};

// ---------------------------------------------------------------------------------------------
// Icons (the same line icons the old web UI drew, as SVG files embedded in the program)
// ---------------------------------------------------------------------------------------------

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../../assets/icons/", $name, ".svg")))),*];
    };
}

icons!(
    "bolt", "book", "brain", "calc", "chat", "check", "chevron", "chip", "clip", "clock", "code", "compress", "copy", "cube", "diff",
    "download", "edit", "file", "folder", "gear", "git", "globe", "image", "layers", "link", "list", "more", "pin", "play", "plug", "plus",
    "power", "refresh", "search", "send", "server", "shield", "sparkle", "speaker", "stop", "telescope", "terminal", "trash", "undo",
    "user", "warn", "x",
);

/// The UI's icons (and the logo), embedded in the binary.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(p, _)| *p == path).map(|(_, b)| Cow::Borrowed(*b)))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(p, _)| SharedString::from(*p)).collect())
    }
}

pub fn icon(name: &'static str, size: f32, color: impl Into<gpui::Hsla>) -> gpui::Svg {
    let path: &'static str = ICONS.iter().find(|(p, _)| p.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg")) == Some(name)).map(|(p, _)| *p).unwrap_or("icons/x.svg");
    svg().path(path).size(px(size)).flex_none().text_color(color.into())
}

/// Lumen's logo, decoded once.
pub fn logo() -> std::sync::Arc<gpui::Image> {
    static LOGO: std::sync::OnceLock<std::sync::Arc<gpui::Image>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, include_bytes!("../../assets/logo.png").to_vec())))
        .clone()
}

// ---------------------------------------------------------------------------------------------
// Text editor
// ---------------------------------------------------------------------------------------------

/// What a key did to an `Editor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// the text or the caret changed
    Changed,
    /// Enter in a one-line field, or Enter without Shift in the composer
    Submit,
    /// not an editing key (the page may use it)
    Ignored,
}

/// Plain text with a caret and a selection: typing, Backspace/Delete (Ctrl: a word), ←/→ (Ctrl: a word),
/// Home/End, ↑/↓ between lines, Shift with any of them selects, Ctrl+A/C/X/V, Ctrl+Z / Ctrl+Y. What is typed comes
/// from the system (`gui/input.rs`), so Caps Lock, AltGr, accents and input methods work. The mouse places the caret,
/// drags a selection, double-click selects a word and triple-click a line. One-line fields scroll sideways
/// to keep the caret in view; multi-line ones scroll up and down.
pub struct Editor {
    pub buf: TextBuf,
    pub focus: FocusHandle,
    pub hint: SharedString,
    ui: Rc<EditorUi>,
}

/// What the window remembers between frames: the laid-out text (for the mouse and ↑/↓), mouse presses
/// waiting to be applied, the scroll position.
#[derive(Default)]
struct EditorUi {
    layout: RefCell<Option<TextLayout>>,
    /// set once the text has been painted (`TextLayout` panics when asked before that)
    painted: Cell<bool>,
    pending: RefCell<Vec<Mouse>>,
    dragging: Cell<bool>,
    /// one-line fields: how far the text is shifted left
    x_off: Cell<f32>,
    /// multi-line: the scroll container
    scroll: ScrollHandle,
    /// (caret, text length) when the caret was last kept in view: only a change scrolls again, so the
    /// mouse wheel isn't fought
    shown: Cell<(usize, usize)>,
}

#[derive(Clone, Copy, Debug)]
enum Mouse {
    /// display index, Shift held, click count
    Down(usize, bool, usize),
    Drag(usize),
}

/// The editing state behind an `Editor` (kept apart so it can be tested without a window).
#[derive(Default)]
pub struct TextBuf {
    pub text: String,
    /// byte offset of the caret (always on a char boundary)
    pub caret: usize,
    /// the other end of the selection, when there is one
    pub anchor: Option<usize>,
    pub multiline: bool,
    /// Enter without Shift submits (the composer, chat edits). Off: Enter breaks the line (multi-line fields
    /// in Settings).
    pub enter_submits: bool,
    pub secret: bool,
    pub max_len: usize,
    /// text still being composed (a dead key waiting for its letter, an input method)
    pub marked: Option<Range<usize>>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    /// the last change, so that a run of the same one is undone at once
    last: Change,
}

/// The text and caret before a change.
struct Snap {
    text: String,
    caret: usize,
    anchor: Option<usize>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Change {
    #[default]
    Other,
    Typing,
    Deleting,
}

/// Undo steps kept, and their text together (bytes).
const MAX_UNDO: usize = 100;
const MAX_UNDO_BYTES: usize = 4 << 20;

impl std::ops::Deref for Editor {
    type Target = TextBuf;
    fn deref(&self) -> &TextBuf {
        &self.buf
    }
}

impl std::ops::DerefMut for Editor {
    fn deref_mut(&mut self) -> &mut TextBuf {
        &mut self.buf
    }
}

impl Editor {
    pub fn new<T: 'static>(cx: &mut Context<T>, hint: impl Into<SharedString>, multiline: bool) -> Self {
        Self { buf: TextBuf { multiline, enter_submits: multiline, max_len: 200_000, ..Default::default() }, focus: cx.focus_handle(), hint: hint.into(), ui: Rc::default() }
    }

    /// A multi-line field where Enter breaks the line (Settings).
    pub fn area<T: 'static>(cx: &mut Context<T>, hint: impl Into<SharedString>) -> Self {
        let mut e = Self::new(cx, hint, true);
        e.enter_submits = false;
        e
    }

    pub fn with_text<T: 'static>(cx: &mut Context<T>, text: impl Into<String>, hint: impl Into<SharedString>) -> Self {
        let mut e = Self::new(cx, hint, false);
        e.set(text);
        e
    }
}

/// Byte offset of the `n`th UTF-16 unit.
fn from_utf16(s: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= n {
            return i;
        }
        units += c.len_utf16();
    }
    s.len()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl TextBuf {
    pub fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.forget();
    }

    pub fn take(&mut self) -> String {
        self.caret = 0;
        self.forget();
        std::mem::take(&mut self.text)
    }

    /// Another text: nothing of the old one can be undone, selected or composed.
    fn forget(&mut self) {
        self.anchor = None;
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.last = Change::Other;
    }

    fn snap(&self) -> Snap {
        Snap { text: self.text.clone(), caret: self.caret, anchor: self.anchor }
    }

    /// Called before the text changes.
    fn remember(&mut self, change: Change) {
        self.redo.clear();
        if change == Change::Other || change != self.last || self.undo.is_empty() {
            self.undo.push(self.snap());
            while self.undo.len() > MAX_UNDO || (self.undo.len() > 1 && self.undo.iter().map(|s| s.text.len()).sum::<usize>() > MAX_UNDO_BYTES) {
                self.undo.remove(0);
            }
        }
        self.last = change;
    }

    /// One step back, or with `forward` one step forward again.
    fn time_travel(&mut self, forward: bool) -> Edit {
        let Some(to) = (if forward { self.redo.pop() } else { self.undo.pop() }) else { return Edit::Ignored };
        let now = self.snap();
        if forward { self.undo.push(now) } else { self.redo.push(now) };
        (self.text, self.caret, self.anchor) = (to.text, to.caret, to.anchor);
        self.marked = None;
        self.last = Change::Other;
        Edit::Changed
    }

    /// Text from the keyboard or an input method. It replaces `range`, else what is being composed, else the selection.
    /// `mark`: it is still being composed; `sel`: where in it the caret goes (UTF-16, as systems count).
    pub fn input(&mut self, range: Option<Range<usize>>, s: &str, mark: bool, sel: Option<Range<usize>>) {
        if s.is_empty() && range.is_none() && self.marked.is_none() {
            return;
        }
        let composing = self.marked.take();
        if composing.is_none() {
            let plain = range.is_none() && self.selection().is_none() && !mark;
            self.remember(if plain { Change::Typing } else { Change::Other });
        }
        if let Some(r) = range.or(composing) {
            let end = self.text.floor_char_boundary(r.end);
            self.anchor = Some(self.text.floor_char_boundary(r.start).min(end));
            self.caret = end;
        }
        let at = self.selection().map_or(self.caret, |r| r.start);
        self.insert(s);
        if mark && self.caret > at {
            self.marked = Some(at..self.caret);
            if let Some(sel) = sel {
                self.caret = at + from_utf16(&self.text[at..self.caret], sel.end);
            }
        }
        // (a word at a time)
        if s.ends_with(char::is_whitespace) {
            self.last = Change::Other;
        }
    }

    pub fn to_utf16(&self, r: Range<usize>) -> Range<usize> {
        let n = |i: usize| self.text[..self.text.floor_char_boundary(i)].encode_utf16().count();
        n(r.start)..n(r.end)
    }

    pub fn range_from_utf16(&self, r: Range<usize>) -> Range<usize> {
        from_utf16(&self.text, r.start)..from_utf16(&self.text, r.end)
    }

    /// The selected range, when something is selected.
    pub fn selection(&self) -> Option<Range<usize>> {
        let a = self.anchor?;
        (a != self.caret).then(|| a.min(self.caret)..a.max(self.caret))
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.caret = self.text.len();
    }

    fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some(r) => {
                self.text.replace_range(r.clone(), "");
                self.caret = r.start;
                self.anchor = None;
                true
            }
            None => {
                self.anchor = None;
                false
            }
        }
    }

    /// Moves the caret; with `extend` the selection grows from where it was.
    fn move_to(&mut self, i: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.caret);
        } else {
            self.anchor = None;
        }
        self.caret = i.min(self.text.len());
        self.marked = None;
        self.last = Change::Other;
    }

    fn insert(&mut self, s: &str) {
        self.delete_selection();
        let s: String = if self.multiline { s.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect() } else { s.chars().filter(|c| !c.is_control()).collect() };
        let room = self.max_len.saturating_sub(self.text.len());
        let mut s = s;
        if s.len() > room {
            let mut cut = room;
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            s.truncate(cut);
        }
        self.text.insert_str(self.caret, &s);
        self.caret += s.len();
    }

    fn prev(&self, i: usize) -> usize {
        self.text[..i].char_indices().next_back().map(|(j, _)| j).unwrap_or(0)
    }

    fn next(&self, i: usize) -> usize {
        self.text[i..].chars().next().map(|c| i + c.len_utf8()).unwrap_or(i)
    }

    /// Start of the word before `i` (skipping spaces and punctuation first), as Ctrl+← goes.
    fn word_left(&self, i: usize) -> usize {
        let mut j = i;
        while j > 0 && !is_word(self.text[..j].chars().next_back().unwrap_or(' ')) {
            j = self.prev(j);
        }
        while j > 0 && is_word(self.text[..j].chars().next_back().unwrap_or(' ')) {
            j = self.prev(j);
        }
        j
    }

    /// End of the word after `i`, as Ctrl+→ goes.
    fn word_right(&self, i: usize) -> usize {
        let mut j = i;
        while j < self.text.len() && !is_word(self.text[j..].chars().next().unwrap_or(' ')) {
            j = self.next(j);
        }
        while j < self.text.len() && is_word(self.text[j..].chars().next().unwrap_or(' ')) {
            j = self.next(j);
        }
        j
    }

    /// Selects the word (or the run of spaces / the symbol) at `i`.
    pub fn select_word(&mut self, i: usize) {
        let i = i.min(self.text.len());
        let at = self.text[i..].chars().next().or_else(|| self.text[..i].chars().next_back());
        let Some(c) = at else { return };
        let same = |x: char| if is_word(c) { is_word(x) } else if c.is_whitespace() { x.is_whitespace() && x != '\n' } else { x == c };
        let mut s = i;
        while s > 0 && self.text[..s].chars().next_back().is_some_and(same) {
            s = self.prev(s);
        }
        let mut e = i;
        while e < self.text.len() && self.text[e..].chars().next().is_some_and(same) {
            e = self.next(e);
        }
        self.anchor = Some(s);
        self.caret = e;
    }

    fn line_start(&self, i: usize) -> usize {
        self.text[..i].rfind('\n').map(|j| j + 1).unwrap_or(0)
    }

    fn line_end(&self, i: usize) -> usize {
        self.text[i..].find('\n').map(|j| i + j).unwrap_or(self.text.len())
    }

    fn column(&self, i: usize) -> usize {
        self.text[self.line_start(i)..i].chars().count()
    }

    fn at_column(&self, start: usize, col: usize) -> usize {
        let end = self.line_end(start);
        self.text[start..end].char_indices().nth(col).map(|(j, _)| start + j).unwrap_or(end)
    }

    /// Apply a key. `clipboard` is the clipboard's text when the key is Ctrl+V; `copy` receives text for
    /// Ctrl+C / Ctrl+X. ↑/↓ go by text line here (`Editor::key` goes by the wrapped lines on screen). Letters are
    /// ignored: they come as text (`input`).
    pub fn key(&mut self, k: &Keystroke, clipboard: Option<String>, copy: &mut Option<String>) -> Edit {
        let cmd = is_cmd(k);
        let shift = k.modifiers.shift;
        if cmd {
            return match k.key.as_str() {
                "z" => self.time_travel(shift),
                "y" => self.time_travel(true),
                "a" => {
                    self.select_all();
                    Edit::Changed
                }
                "c" => match self.selection() {
                    Some(r) if !self.secret => {
                        *copy = Some(self.text[r].to_string());
                        Edit::Ignored
                    }
                    _ => Edit::Ignored,
                },
                "x" => match self.selection() {
                    Some(r) if !self.secret => {
                        *copy = Some(self.text[r].to_string());
                        self.remember(Change::Other);
                        self.delete_selection();
                        Edit::Changed
                    }
                    _ => Edit::Ignored,
                },
                "v" => match clipboard {
                    Some(t) => {
                        self.remember(Change::Other);
                        self.insert(&t);
                        Edit::Changed
                    }
                    None => Edit::Ignored,
                },
                "backspace" => {
                    self.remember(Change::Deleting);
                    if !self.delete_selection() {
                        let cut = self.word_left(self.caret);
                        self.text.replace_range(cut..self.caret, "");
                        self.caret = cut;
                    }
                    Edit::Changed
                }
                "delete" => {
                    self.remember(Change::Deleting);
                    if !self.delete_selection() {
                        let end = self.word_right(self.caret);
                        self.text.replace_range(self.caret..end, "");
                    }
                    Edit::Changed
                }
                "left" => {
                    self.move_to(self.word_left(self.caret), shift);
                    Edit::Changed
                }
                "right" => {
                    self.move_to(self.word_right(self.caret), shift);
                    Edit::Changed
                }
                "home" => {
                    self.move_to(0, shift);
                    Edit::Changed
                }
                "end" => {
                    self.move_to(self.text.len(), shift);
                    Edit::Changed
                }
                "enter" if self.multiline => Edit::Submit,
                _ => Edit::Ignored,
            };
        }
        match k.key.as_str() {
            "enter" if self.multiline && (shift || !self.enter_submits) => {
                self.remember(Change::Other);
                self.insert("\n");
                Edit::Changed
            }
            "enter" => Edit::Submit,
            "backspace" => {
                if self.caret > 0 || self.selection().is_some() {
                    self.remember(Change::Deleting);
                }
                if !self.delete_selection() && self.caret > 0 {
                    let p = self.prev(self.caret);
                    self.text.replace_range(p..self.caret, "");
                    self.caret = p;
                }
                Edit::Changed
            }
            "delete" => {
                if self.caret < self.text.len() || self.selection().is_some() {
                    self.remember(Change::Deleting);
                }
                if !self.delete_selection() {
                    let n = self.next(self.caret);
                    self.text.replace_range(self.caret..n, "");
                }
                Edit::Changed
            }
            "left" => {
                match self.selection() {
                    Some(r) if !shift => self.move_to(r.start, false),
                    _ => self.move_to(self.prev(self.caret), shift),
                }
                Edit::Changed
            }
            "right" => {
                match self.selection() {
                    Some(r) if !shift => self.move_to(r.end, false),
                    _ => self.move_to(self.next(self.caret), shift),
                }
                Edit::Changed
            }
            "home" => {
                self.move_to(self.line_start(self.caret), shift);
                Edit::Changed
            }
            "end" => {
                self.move_to(self.line_end(self.caret), shift);
                Edit::Changed
            }
            "up" if self.multiline => {
                let start = self.line_start(self.caret);
                if start == 0 {
                    return Edit::Ignored;
                }
                let col = self.column(self.caret);
                self.move_to(self.at_column(self.line_start(start - 1), col), shift);
                Edit::Changed
            }
            "down" if self.multiline => {
                let end = self.line_end(self.caret);
                if end == self.text.len() {
                    return Edit::Ignored;
                }
                let col = self.column(self.caret);
                self.move_to(self.at_column(end + 1, col), shift);
                Edit::Changed
            }
            "tab" if self.multiline => {
                self.remember(Change::Other);
                self.insert("    ");
                Edit::Changed
            }
            "escape" => {
                if self.selection().is_some() {
                    self.anchor = None;
                    Edit::Changed
                } else {
                    Edit::Ignored
                }
            }
            _ => Edit::Ignored,
        }
    }

    /// The text as drawn: dots for a secret, a space when empty (so the line has a height).
    fn shown(&self) -> String {
        if self.secret {
            "•".repeat(self.text.chars().count())
        } else if self.text.is_empty() {
            " ".into()
        } else {
            self.text.clone()
        }
    }

    /// Byte offset in the text → in `shown()`.
    fn text_to_shown(&self, i: usize) -> usize {
        if self.secret {
            self.text[..i.min(self.text.len())].chars().count() * '•'.len_utf8()
        } else {
            i.min(self.text.len())
        }
    }

    /// Byte offset in `shown()` → in the text.
    fn shown_to_text(&self, i: usize) -> usize {
        let i = if self.secret { self.text.char_indices().nth(i / '•'.len_utf8()).map(|(j, _)| j).unwrap_or(self.text.len()) } else { i.min(self.text.len()) };
        let mut i = i;
        while !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }
}

impl Editor {
    /// A key, with ↑/↓ moving between the lines as wrapped on screen.
    pub fn key(&mut self, k: &Keystroke, clipboard: Option<String>, copy: &mut Option<String>) -> Edit {
        let plain = !(k.modifiers.control || k.modifiers.platform || k.modifiers.alt);
        if self.multiline && plain && (k.key == "up" || k.key == "down") && self.ui.painted.get() {
            if let Some(layout) = self.ui.layout.borrow().clone() {
                let at = self.text_to_shown(self.caret);
                if let Some(p) = layout.position_for_index(at) {
                    let lh = layout.line_height();
                    let b = layout.bounds();
                    let y = if k.key == "up" { p.y - lh * 0.5 } else { p.y + lh * 1.5 };
                    if y < b.top() || y > b.bottom() {
                        // already on the first / last line: to the start / end, then the page may use it
                        let end = if k.key == "up" { 0 } else { self.text.len() };
                        if self.caret == end && self.selection().is_none() {
                            return Edit::Ignored;
                        }
                        self.buf.move_to(end, k.modifiers.shift);
                        return Edit::Changed;
                    }
                    let i = layout.index_for_position(gpui::point(p.x, y)).unwrap_or_else(|i| i);
                    let i = self.shown_to_text(i);
                    self.buf.move_to(i, k.modifiers.shift);
                    return Edit::Changed;
                }
            }
        }
        self.buf.key(k, clipboard, copy)
    }

    /// Where a place in the text is on screen (an input method puts its window there).
    pub fn place(&self, i: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
        let layout = self.ui.layout.borrow().clone().filter(|_| self.ui.painted.get())?;
        let p = layout.position_for_index(self.text_to_shown(i).min(layout.len()))?;
        Some(gpui::Bounds::new(p, gpui::size(px(1.5), layout.line_height())))
    }

    /// Applies the mouse presses since the last frame (called before rendering and before keys).
    pub fn apply_mouse(&mut self) {
        let pending: Vec<Mouse> = self.ui.pending.borrow_mut().drain(..).collect();
        for m in pending {
            match m {
                Mouse::Down(i, shift, clicks) => {
                    let i = self.shown_to_text(i);
                    match clicks {
                        1 => self.buf.move_to(i, shift),
                        2 => self.buf.select_word(i),
                        _ => {
                            let (s, e) = (self.line_start(i), self.line_end(i));
                            self.buf.anchor = Some(s);
                            self.buf.caret = e;
                        }
                    }
                }
                Mouse::Drag(i) => {
                    let i = self.shown_to_text(i);
                    self.buf.anchor.get_or_insert(self.buf.caret);
                    self.buf.caret = i;
                }
            }
        }
    }

    pub fn render(&self, id: impl Into<gpui::ElementId>, t: Theme, window: &Window) -> Stateful<Div> {
        let focused = self.focus.is_focused(window);
        let empty = self.text.is_empty();
        let multiline = self.multiline;
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        if let Some(r) = self.selection() {
            let mut sel = t.accent;
            sel.a = if focused { 0.35 } else { 0.18 };
            highlights.push((self.text_to_shown(r.start)..self.text_to_shown(r.end), HighlightStyle { background_color: Some(sel.into()), ..Default::default() }));
        }
        if let Some(r) = self.marked.clone().filter(|r| r.end <= self.text.len()) {
            let line = gpui::UnderlineStyle { thickness: px(1.), color: Some(t.text2.into()), wavy: false };
            highlights = vec![(self.text_to_shown(r.start)..self.text_to_shown(r.end), HighlightStyle { underline: Some(line), ..Default::default() })];
        }
        let styled = StyledText::new(self.shown()).with_highlights(highlights);
        let layout = styled.layout().clone();
        *self.ui.layout.borrow_mut() = Some(layout.clone());
        let caret = (focused && self.selection().is_none()).then(|| self.text_to_shown(self.caret));
        let state = (self.caret, self.text.len());
        let ui = self.ui.clone();
        let caret_color = t.brand_a;
        // paints the caret, keeps it in view and follows a drag (after the text is laid out)
        let overlay = {
            let ui = ui.clone();
            let layout = layout.clone();
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    ui.painted.set(true);
                    let lh = layout.line_height();
                    if focused && ui.shown.get() != state {
                        ui.shown.set(state);
                        if let Some(p) = layout.position_for_index(caret.unwrap_or(0).min(layout.len())) {
                            if multiline {
                                let view = ui.scroll.bounds();
                                let mut off = ui.scroll.offset();
                                let before = off;
                                if p.y < view.top() {
                                    off.y += view.top() - p.y;
                                } else if p.y + lh > view.bottom() {
                                    off.y -= p.y + lh - view.bottom();
                                }
                                if off != before {
                                    ui.scroll.set_offset(off);
                                    window.request_animation_frame();
                                }
                            } else {
                                let x = f32::from(p.x);
                                let (left, right) = (f32::from(bounds.left()) + 12., f32::from(bounds.right()) - 12.);
                                let old = ui.x_off.get();
                                let new = if x > right { old + (x - right) } else if x < left { (old - (left - x)).max(0.) } else { old };
                                if new != old {
                                    ui.x_off.set(new);
                                    window.request_animation_frame();
                                }
                            }
                        }
                    }
                    if let Some(c) = caret {
                        if let Some(p) = layout.position_for_index(c.min(layout.len())) {
                            window.paint_quad(gpui::fill(gpui::Bounds::new(p, gpui::size(px(1.5), lh)), caret_color));
                        }
                    }
                    if ui.dragging.get() {
                        let (ui2, layout2) = (ui.clone(), layout.clone());
                        window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, window, _| {
                            if phase == gpui::DispatchPhase::Bubble && ui2.dragging.get() {
                                if ev.pressed_button == Some(gpui::MouseButton::Left) {
                                    let i = layout2.index_for_position(ev.position).unwrap_or_else(|i| i);
                                    ui2.pending.borrow_mut().push(Mouse::Drag(i));
                                    window.refresh();
                                } else {
                                    ui2.dragging.set(false);
                                }
                            }
                        });
                        let ui3 = ui.clone();
                        window.on_mouse_event(move |_: &gpui::MouseUpEvent, _, _, _| ui3.dragging.set(false));
                    }
                },
            )
            .absolute()
            .inset_0()
        };
        let text = div()
            .relative()
            .when(!multiline, |d| d.flex_none().left(px(-self.ui.x_off.get())))
            .when(multiline, |d| d.w_full())
            .child(styled)
            // (a one-line field's text box is as wide as its text, so the hint isn't tied to its right edge)
            .when(empty, |d| d.child(div().absolute().top_0().left_0().text_color(t.text3).when(multiline, |h| h.right_0()).when(!multiline, |h| h.whitespace_nowrap()).child(self.hint.clone())));
        let focus = self.focus.clone();
        let down_layout = layout;
        div()
            .id(id.into())
            .track_focus(&self.focus)
            .on_mouse_down(gpui::MouseButton::Left, move |ev, window, _| {
                window.focus(&focus);
                if ui.painted.get() {
                    let i = down_layout.index_for_position(ev.position).unwrap_or_else(|i| i);
                    ui.pending.borrow_mut().push(Mouse::Down(i, ev.modifiers.shift, ev.click_count.max(1)));
                    ui.dragging.set(ev.click_count <= 1);
                }
                window.refresh();
            })
            .cursor_text()
            .text_size(px(14.))
            .text_color(t.text)
            .when(self.secret && !empty, |d| d.font_family(MONO))
            .when(!multiline, |d| d.whitespace_nowrap().overflow_hidden().min_w(px(0.)))
            .when(multiline, |d| d.overflow_y_scroll().track_scroll(&self.ui.scroll))
            .child(text)
            .child(overlay)
    }

    /// A boxed one-line field.
    pub fn field(&self, id: impl Into<gpui::ElementId>, t: Theme, window: &Window) -> Stateful<Div> {
        let focused = self.focus.is_focused(window);
        self.render(id, t, window)
            .h(px(36.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(10.))
            .bg(t.surface)
            .border_1()
            .border_color(if focused { t.brand_a } else { t.line2 })
    }

    /// A boxed multi-line field (Settings), growing up to `max_h` and then scrolling.
    pub fn area_box(&self, id: impl Into<gpui::ElementId>, t: Theme, window: &Window, min_h: f32, max_h: f32) -> Stateful<Div> {
        let focused = self.focus.is_focused(window);
        self.render(id, t, window)
            .min_h(px(min_h))
            .max_h(px(max_h))
            .px(px(12.))
            .py(px(9.))
            .line_height(px(21.))
            .rounded(px(10.))
            .bg(t.surface)
            .border_1()
            .border_color(if focused { t.brand_a } else { t.line2 })
    }
}

/// Ctrl (⌘) is held. Not AltGr, which Windows reports as Ctrl+Alt: it types characters.
pub fn is_cmd(k: &Keystroke) -> bool {
    (k.modifiers.control && !k.modifiers.alt) || k.modifiers.platform
}

thread_local! {
    /// The copy button pressed last and when: it shows a check for a moment.
    static COPIED: RefCell<Option<(String, std::time::Instant)>> = const { RefCell::new(None) };
}
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1400);

/// Copies `text`; the button called `key` shows a check for a moment.
pub fn copy(key: &str, text: String, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    COPIED.with(|c| *c.borrow_mut() = Some((key.to_string(), std::time::Instant::now())));
    window.refresh();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
}

pub fn copied(key: &str) -> bool {
    COPIED.with(|c| c.borrow().as_ref().is_some_and(|(k, at)| k == key && at.elapsed() < COPIED_FOR))
}

// ---------------------------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

pub fn button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, kind: Kind, enabled: bool, t: Theme) -> Stateful<Div> {
    let b = div()
        .id(id.into())
        .h(px(34.))
        .px(px(14.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(10.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label.into());
    styled_button(b, kind, enabled, t)
}

pub fn icon_button(id: impl Into<gpui::ElementId>, name: &'static str, label: impl Into<SharedString>, kind: Kind, enabled: bool, t: Theme) -> Stateful<Div> {
    let label = label.into();
    let color = match kind {
        Kind::Primary => rgb(0xffffff),
        Kind::Danger => t.bad,
        Kind::Ghost => t.text2,
        Kind::Secondary => t.text,
    };
    let b = div()
        .id(id.into())
        .h(px(34.))
        .px(px(if label.is_empty() { 9. } else { 13. }))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .rounded(px(10.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(icon(name, 16., color))
        .when(!label.is_empty(), |d| d.child(label));
    styled_button(b, kind, enabled, t)
}

fn styled_button(b: Stateful<Div>, kind: Kind, enabled: bool, t: Theme) -> Stateful<Div> {
    let b = match kind {
        Kind::Primary => b.bg(linear_gradient(135., linear_color_stop(t.brand_a, 0.), linear_color_stop(t.brand_b, 1.))).text_color(rgb(0xffffff)),
        Kind::Secondary => b.bg(t.surface2).border_1().border_color(t.line2).text_color(t.text),
        Kind::Ghost => b.text_color(t.text2),
        Kind::Danger => b.bg(t.surface2).border_1().border_color(t.line2).text_color(t.bad),
    };
    if enabled {
        let hover = t.surface3;
        b.cursor_pointer()
            .when(kind == Kind::Primary, |b| b.hover(|s| s.opacity(0.9)))
            .when(kind != Kind::Primary, move |b| b.hover(move |s| s.bg(hover)))
            .active(|s| s.opacity(0.8))
    } else {
        b.opacity(0.45)
    }
}

/// A small on/off pill (thinking, web, research…).
pub fn toggle_pill(id: impl Into<gpui::ElementId>, name: &'static str, label: impl Into<SharedString>, on: bool, t: Theme) -> Stateful<Div> {
    let (bg, fg, border) = if on { (t.accent_soft, t.accent, t.accent) } else { (t.surface2, t.text2, t.line2) };
    let hover = t.surface3;
    div()
        .id(id.into())
        .h(px(28.))
        .px(px(10.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(px(99.))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(!on, move |d| d.hover(move |s| s.bg(hover)))
        .child(icon(name, 14., fg))
        .child(label.into())
}

/// A switch with its label and a note, for Settings.
pub fn switch_row(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, note: impl Into<SharedString>, on: bool, t: Theme) -> Stateful<Div> {
    let note: SharedString = note.into();
    let knob = div().size(px(16.)).rounded(px(8.)).bg(rgb(0xffffff));
    let track = div()
        .w(px(36.))
        .h(px(20.))
        .flex_none()
        .rounded(px(10.))
        .p(px(2.))
        .flex()
        .when(on, |d| d.justify_end().bg(t.accent))
        .when(!on, |d| d.bg(t.surface3))
        .child(knob);
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(6.))
        .cursor_pointer()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_size(px(13.5)).child(label.into()))
                // (no empty line under a label without a note: it pushed the label above the switch's middle)
                .when(!note.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(t.text3).child(note))),
        )
        .child(track)
}

/// A row of choices, one selected (segmented control).
pub fn segmented<'a>(id: &'static str, options: impl IntoIterator<Item = (&'a str, String)>, selected: &str, t: Theme) -> (Div, Vec<(String, Stateful<Div>)>) {
    let mut items = Vec::new();
    for (i, (value, label)) in options.into_iter().enumerate() {
        let on = value == selected;
        let hover = t.surface3;
        let d = div()
            .id((id, i))
            .px(px(12.))
            .h(px(28.))
            .flex()
            .items_center()
            .rounded(px(7.))
            .text_size(px(12.5))
            .cursor_pointer()
            .when(on, |d| d.bg(t.surface).text_color(t.text).font_weight(FontWeight::MEDIUM))
            .when(!on, move |d| d.text_color(t.text2).hover(move |s| s.bg(hover)))
            .child(label);
        items.push((value.to_string(), d));
    }
    (div().flex().flex_wrap().gap(px(2.)).p(px(3.)).rounded(px(10.)).bg(t.surface2).border_1().border_color(t.line), items)
}

// ---------------------------------------------------------------------------------------------
// Surfaces and labels
// ---------------------------------------------------------------------------------------------

pub fn card(t: Theme) -> Div {
    div().flex().flex_col().gap(px(12.)).p(px(18.)).rounded(px(14.)).bg(t.surface).border_1().border_color(t.line)
}

pub fn section_title(t: Theme, name: &'static str, title: impl Into<SharedString>, sub: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().size(px(30.)).flex_none().rounded(px(9.)).bg(t.accent_soft).flex().items_center().justify_center().child(icon(name, 16., t.accent)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                // (never squeezed to a letter a line by what sits beside it)
                .min_w(px(140.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
                // (wraps: a card beside another is narrower than the page)
                .child(div().text_size(px(12.)).text_color(t.text3).child(sub.into())),
        )
}

pub fn page_header(t: Theme, kicker: &str, title: impl Into<SharedString>, sub: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.accent).child(kicker.to_uppercase()))
        .child(div().text_size(px(26.)).font_weight(FontWeight::BOLD).child(title.into()))
        .child(div().text_size(px(13.)).text_color(t.text3).child(sub.into()))
}

pub fn chip(t: Theme, text: impl Into<SharedString>, color: Rgba) -> Div {
    let mut soft = color;
    soft.a = if t.dark { 0.16 } else { 0.12 };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(2.))
        .rounded(px(99.))
        .bg(soft)
        .text_color(color)
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(text.into())
}

/// A clickable row of a list (assistants, MCP servers): an icon, a name over a one-line summary, an
/// optional badge and a chevron; it opens to show its fields below. Callers add the click and any buttons.
pub fn list_row(id: impl Into<gpui::ElementId>, t: Theme, open: bool, leading: Div, title: String, sub: String, badge: Option<Div>) -> Stateful<Div> {
    let hover = t.surface2;
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .rounded(px(12.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(leading)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).overflow_hidden().whitespace_nowrap().text_ellipsis().child(title))
                .child(div().text_size(px(12.)).text_color(t.text3).overflow_hidden().whitespace_nowrap().text_ellipsis().child(sub)),
        )
        .children(badge)
        // (the chevron points down when open, right when closed)
        .child(icon("chevron", 14., t.text3).when(!open, |s| s.with_transformation(gpui::Transformation::rotate(gpui::radians(-std::f32::consts::FRAC_PI_2)))))
}

/// The first `max` characters of `s` on one line (line breaks become spaces).
pub fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max.saturating_sub(1)).collect::<String>())
    } else {
        flat
    }
}

pub fn dot(color: impl Into<gpui::Hsla>, size: f32) -> Div {
    div().size(px(size)).flex_none().rounded(px(size / 2.)).bg(color.into())
}

/// A thin progress bar (0..=1).
pub fn bar(t: Theme, frac: f32, color: Rgba) -> Div {
    div().h(px(6.)).w_full().rounded(px(3.)).bg(t.surface3).child(div().h_full().rounded(px(3.)).bg(color).w(gpui::relative(frac.clamp(0., 1.))))
}

// ---------------------------------------------------------------------------------------------
// Tooltip
// ---------------------------------------------------------------------------------------------

pub struct Tip {
    lines: Vec<String>,
    dark: bool,
}

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, fg, border) = if self.dark { (rgb(0x262b36), rgb(0xf2f4f8), gpui::rgba(0xffffff26)) } else { (rgb(0xffffff), rgb(0x141821), gpui::rgba(0x141e3c26)) };
        // A tip that wraps gets an exact width: with only max_w GPUI measured the wrapped lines against the
        // unbounded width, kept the one-line height and drew the second line over the next one.
        let wraps = self.lines.iter().any(|l| l.chars().count() > 58);
        div()
            .flex()
            .flex_col()
            .when(wraps, |d| d.w(px(420.)))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_color(fg)
            .text_size(px(12.))
            .font_family(FONT)
            .children(self.lines.iter().enumerate().map(|(i, l)| div().when(i == 0 && self.lines.len() > 1, |d| d.font_weight(FontWeight::SEMIBOLD)).child(l.clone())))
    }
}

/// A tooltip builder for `.tooltip(...)`; with several lines the first is bold.
pub fn tip(lines: Vec<String>, dark: bool) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip { lines: lines.clone(), dark }).into()
}

// ---------------------------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------------------------

/// A page column's exact width: the room next to the sidebar (272 px), at most `max`. An exact width, not
/// w_full + max_w: with max_w GPUI measured wrapped text against the wider page first and kept that shorter
/// height, so the end of a long page could not be scrolled to.
/// Cards on a grid of `cols` equal columns that fills the width. `spans` gives each card its (columns, rows), in
/// order; cards past the list take a whole row. Cards in a row are as tall as the tallest and a card spanning two
/// rows is as tall as both, so tops and bottoms line up. `stack` (a narrow page) puts every card in a row of its own.
pub fn card_grid(cards: Vec<AnyElement>, cols: u16, spans: &[(u16, u16)], stack: bool) -> Div {
    let mut grid = div().grid().grid_cols(if stack { 1 } else { cols }).gap(px(16.));
    for (i, card) in cards.into_iter().enumerate() {
        let (c, r) = if stack { (1, 1) } else { spans.get(i).copied().unwrap_or((cols, 1)) };
        // (a one-cell grid of its own: the card fills the cell, also its height)
        grid = grid.child(div().grid().grid_cols(1).col_span(c).row_span(r).child(card));
    }
    grid
}

/// Below this content width a page shows its cards one per row.
pub const GRID_MIN: f32 = 760.;

pub fn page_width(window: &gpui::Window, max: f32) -> f32 {
    (window.viewport_size().width / px(1.) - 272.).clamp(320., max)
}

pub fn fmt_bytes(b: u64) -> String {
    if b == 0 {
        return "0 GB".into();
    }
    let g = b as f64 / 1_073_741_824.0;
    if g >= 1.0 {
        format!("{:.*} GB", if g >= 10.0 { 1 } else { 2 }, g)
    } else {
        format!("{:.0} MB", b as f64 / 1_048_576.0)
    }
}

/// Context sizes in tokens, in the same "k" (1024) the choices use: 65536 → "64k", 5000 → "4.9k".
pub fn fmt_ctx(n: u32) -> String {
    let k = n as f64 / 1024.0;
    if n < 1024 {
        n.to_string()
    } else if k < 10.0 {
        format!("{k:.1}k")
    } else {
        format!("{k:.0}k")
    }
}

pub fn fmt_k(n: u64) -> String {
    if n >= 10_000 {
        format!("{:.0}k", n as f64 / 1000.0)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_sizes_use_the_choices_k() {
        assert_eq!(fmt_ctx(131072), "128k");
        assert_eq!(fmt_ctx(65536), "64k");
        assert_eq!(fmt_ctx(40960), "40k");
        assert_eq!(fmt_ctx(5000), "4.9k");
        assert_eq!(fmt_ctx(512), "512");
    }

    fn key(k: &str, ctrl: bool, shift: bool) -> Keystroke {
        Keystroke { modifiers: gpui::Modifiers { control: ctrl, shift, ..Default::default() }, key: k.into(), key_char: None }
    }

    fn ed(multiline: bool) -> TextBuf {
        TextBuf { multiline, enter_submits: multiline, max_len: 1000, ..Default::default() }
    }

    #[test]
    fn editing_with_a_caret() {
        let mut e = ed(true);
        let mut copy = None;
        assert_eq!(e.key(&key("a", false, false), None, &mut copy), Edit::Ignored, "letters come as text, not as keys");
        for c in ["h", "é", "y"] {
            e.input(None, c, false, None);
        }
        assert_eq!(e.text, "héy");
        e.key(&key("left", false, false), None, &mut copy);
        e.key(&key("left", false, false), None, &mut copy);
        e.key(&key("backspace", false, false), None, &mut copy);
        assert_eq!((e.text.as_str(), e.caret), ("éy", 0));
        e.key(&key("end", false, false), None, &mut copy);
        assert_eq!(e.key(&key("enter", false, true), None, &mut copy), Edit::Changed, "Shift+Enter breaks the line");
        e.key(&key("v", true, false), Some("ab\r\ncd".into()), &mut copy);
        assert_eq!(e.text, "éy\nab\ncd");
        e.key(&key("up", false, false), None, &mut copy);
        e.key(&key("home", false, false), None, &mut copy);
        e.input(None, "x", false, None);
        assert_eq!(e.text, "éy\nxab\ncd");
        assert_eq!(e.key(&key("enter", false, false), None, &mut copy), Edit::Submit);
        e.key(&key("a", true, false), None, &mut copy);
        e.key(&key("c", true, false), None, &mut copy);
        assert_eq!(copy.as_deref(), Some("éy\nxab\ncd"));
        e.input(None, "z", false, None);
        assert_eq!(e.text, "z", "typing replaces a select-all");
        e.set("foo bar/baz");
        e.key(&key("backspace", true, false), None, &mut copy);
        assert_eq!(e.text, "foo bar/");
        let mut one = ed(false);
        one.key(&key("v", true, false), Some("a\nb".into()), &mut copy);
        assert_eq!(one.text, "ab", "a field stays one line");
    }

    #[test]
    fn undo_and_redo() {
        let mut e = ed(true);
        let mut copy = None;
        let mut press = |e: &mut TextBuf, k: &str, ctrl: bool, shift: bool| e.key(&key(k, ctrl, shift), Some("PASTE".into()), &mut copy);
        for c in "one two".chars() {
            e.input(None, &c.to_string(), false, None);
        }
        press(&mut e, "z", true, false);
        assert_eq!(e.text, "one ", "a word at a time");
        press(&mut e, "y", true, false);
        assert_eq!(e.text, "one two");
        press(&mut e, "a", true, false);
        press(&mut e, "v", true, false);
        assert_eq!(e.text, "PASTE");
        press(&mut e, "z", true, false);
        assert_eq!((e.text.as_str(), e.selection()), ("one two", Some(0..7)), "what a paste replaced comes back");
        press(&mut e, "z", true, false);
        press(&mut e, "z", true, false);
        assert_eq!(e.text, "");
        assert_eq!(press(&mut e, "z", true, false), Edit::Ignored);
        press(&mut e, "z", true, true);
        assert_eq!(e.text, "one ", "Ctrl+Shift+Z goes forward too");
        for _ in 0..3 {
            press(&mut e, "backspace", false, false);
        }
        press(&mut e, "z", true, false);
        assert_eq!(e.text, "one ", "a run of Backspace is one step");
        e.take();
        assert_eq!(press(&mut e, "z", true, false), Edit::Ignored, "a sent message doesn't come back");
    }

    /// Dead keys and input methods: the text is marked while it is composed, then replaced.
    #[test]
    fn composing_text() {
        let mut e = ed(true);
        e.set("ab");
        e.input(None, "´", true, None);
        assert_eq!((e.text.as_str(), e.marked.clone()), ("ab´", Some(2..4)));
        e.input(None, "é", false, None);
        assert_eq!((e.text.as_str(), e.marked.clone()), ("abé", None));
        e.input(None, "にほ", true, Some(1..1));
        assert_eq!(e.caret, 4 + 3);
        e.input(None, "", true, None);
        assert_eq!((e.text.as_str(), e.marked.clone()), ("abé", None), "cancelled");
        e.select_all();
        e.input(None, "", false, None);
        assert_eq!(e.text, "abé", "nothing typed: the selection stays");
        e.set("a😀b");
        assert_eq!(e.to_utf16(1..5), 1..3);
        assert_eq!(e.range_from_utf16(1..3), 1..5);
        let mut copy = None;
        let mut altgr = key("a", true, false);
        altgr.modifiers.alt = true;
        assert_eq!(e.key(&altgr, None, &mut copy), Edit::Ignored, "AltGr+A is not Ctrl+A");
    }

    #[test]
    fn selecting_and_words() {
        let mut e = ed(false);
        let mut copy = None;
        e.set("hello big world");
        e.key(&key("left", true, true), None, &mut copy);
        assert_eq!(e.selection(), Some(10..15), "Ctrl+Shift+← selects a word");
        e.key(&key("c", true, false), None, &mut copy);
        assert_eq!(copy.take().as_deref(), Some("world"));
        e.input(None, "X", false, None);
        assert_eq!(e.text, "hello big X", "typing replaces the selection");
        e.key(&key("home", false, false), None, &mut copy);
        e.key(&key("right", true, false), None, &mut copy);
        assert_eq!(e.caret, 5, "Ctrl+→ goes to the end of the word");
        e.key(&key("end", false, true), None, &mut copy);
        e.key(&key("backspace", false, false), None, &mut copy);
        assert_eq!(e.text, "hello", "Backspace deletes the selection");
        e.select_word(2);
        assert_eq!(e.selection(), Some(0..5), "double-click selects the word");
        e.key(&key("left", false, false), None, &mut copy);
        assert_eq!((e.caret, e.selection()), (0, None), "← collapses to the start");
        e.key(&key("delete", true, false), None, &mut copy);
        assert_eq!(e.text, "", "Ctrl+Delete removes the word after");

        // multi-line fields in Settings break the line on Enter; the composer sends
        let mut area = ed(true);
        area.enter_submits = false;
        area.set("a");
        assert_eq!(area.key(&key("enter", false, false), None, &mut copy), Edit::Changed);
        assert_eq!(area.text, "a\n");
        let mut secret = ed(false);
        secret.secret = true;
        secret.set("pässword");
        assert_eq!(secret.shown().chars().count(), 8);
        assert_eq!(secret.shown_to_text(secret.text_to_shown(3)), 3, "after \"pä\"");
        assert_eq!(secret.shown_to_text(3 * 8), secret.text.len());
    }

    #[test]
    fn numbers() {
        assert_eq!(fmt_bytes(5 * 1_073_741_824), "5.00 GB");
        assert_eq!(fmt_bytes(12 * 1_073_741_824), "12.0 GB");
        assert_eq!(fmt_bytes(300 * 1_048_576), "300 MB");
        assert_eq!(fmt_k(950), "950");
        assert_eq!(fmt_k(8192), "8.2k");
        assert_eq!(fmt_k(32768), "33k");
    }

    #[test]
    fn every_icon_is_embedded() {
        assert!(ICONS.len() >= 47);
        for (p, b) in ICONS {
            assert!(b.starts_with(b"<svg"), "{p}");
        }
    }
}
