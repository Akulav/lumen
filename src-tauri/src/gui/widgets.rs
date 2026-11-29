//! Building blocks shared by the pages: icons, the text editor (composer and one-line fields), buttons,
//! cards, chips, tooltips and number formatting.

use std::borrow::Cow;
use std::ops::Range;

use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rgb, svg, AnyView, App, AssetSource, Context, Div, FocusHandle, FontWeight,
    HighlightStyle, Keystroke, Rgba, SharedString, Stateful, StyledText, Window,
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

/// Plain text with a caret: typing, Backspace/Delete, Ctrl+Backspace (a word), ←/→/Home/End, ↑/↓ between
/// lines, Ctrl+A (select all; the next key replaces or deletes it), Ctrl+C/X/V. The composer is multi-line
/// (Shift+Enter breaks the line); fields are one line.
pub struct Editor {
    pub buf: TextBuf,
    pub focus: FocusHandle,
    pub hint: SharedString,
}

/// The editing state behind an `Editor` (kept apart so it can be tested without a window).
#[derive(Default)]
pub struct TextBuf {
    pub text: String,
    /// byte offset of the caret (always on a char boundary)
    pub caret: usize,
    pub all_selected: bool,
    pub multiline: bool,
    pub secret: bool,
    pub max_len: usize,
}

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
        Self { buf: TextBuf { multiline, max_len: 200_000, ..Default::default() }, focus: cx.focus_handle(), hint: hint.into() }
    }

    pub fn with_text<T: 'static>(cx: &mut Context<T>, text: impl Into<String>, hint: impl Into<SharedString>) -> Self {
        let mut e = Self::new(cx, hint, false);
        e.set(text);
        e
    }

}

impl TextBuf {
    pub fn set(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.all_selected = false;
    }

    pub fn take(&mut self) -> String {
        self.caret = 0;
        self.all_selected = false;
        std::mem::take(&mut self.text)
    }

    fn insert(&mut self, s: &str) {
        if self.all_selected {
            self.text.clear();
            self.caret = 0;
            self.all_selected = false;
        }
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
    /// Ctrl+C / Ctrl+X.
    pub fn key(&mut self, k: &Keystroke, clipboard: Option<String>, copy: &mut Option<String>) -> Edit {
        let cmd = k.modifiers.control || k.modifiers.platform;
        let shift = k.modifiers.shift;
        if cmd {
            return match k.key.as_str() {
                "a" => {
                    self.all_selected = !self.text.is_empty();
                    Edit::Changed
                }
                "c" if self.all_selected && !self.secret => {
                    *copy = Some(self.text.clone());
                    Edit::Ignored
                }
                "x" if self.all_selected && !self.secret => {
                    *copy = Some(self.take());
                    Edit::Changed
                }
                "v" => match clipboard {
                    Some(t) => {
                        self.insert(&t);
                        Edit::Changed
                    }
                    None => Edit::Ignored,
                },
                "backspace" => {
                    if self.all_selected {
                        self.take();
                        return Edit::Changed;
                    }
                    let before = &self.text[..self.caret];
                    let trimmed = before.trim_end_matches([' ', '\t']);
                    let cut = trimmed.rfind(|c: char| c.is_whitespace() || "/\\.,;:()[]{}".contains(c)).map(|i| i + 1).unwrap_or(0);
                    let cut = if cut == self.caret { self.prev(self.caret) } else { cut };
                    self.text.replace_range(cut..self.caret, "");
                    self.caret = cut;
                    Edit::Changed
                }
                "enter" if self.multiline => Edit::Submit,
                _ => Edit::Ignored,
            };
        }
        let sel = std::mem::take(&mut self.all_selected);
        match k.key.as_str() {
            "enter" if self.multiline && shift => {
                self.all_selected = sel;
                self.insert("\n");
                Edit::Changed
            }
            "enter" => {
                self.all_selected = sel;
                Edit::Submit
            }
            "backspace" | "delete" if sel => {
                self.text.clear();
                self.caret = 0;
                Edit::Changed
            }
            "backspace" => {
                if self.caret == 0 {
                    return Edit::Changed;
                }
                let p = self.prev(self.caret);
                self.text.replace_range(p..self.caret, "");
                self.caret = p;
                Edit::Changed
            }
            "delete" => {
                let n = self.next(self.caret);
                self.text.replace_range(self.caret..n, "");
                Edit::Changed
            }
            "left" => {
                self.caret = if sel { 0 } else { self.prev(self.caret) };
                Edit::Changed
            }
            "right" => {
                self.caret = if sel { self.text.len() } else { self.next(self.caret) };
                Edit::Changed
            }
            "home" => {
                self.caret = self.line_start(self.caret);
                Edit::Changed
            }
            "end" => {
                self.caret = self.line_end(self.caret);
                Edit::Changed
            }
            "up" if self.multiline => {
                let start = self.line_start(self.caret);
                if start == 0 {
                    return Edit::Ignored;
                }
                let col = self.column(self.caret);
                self.caret = self.at_column(self.line_start(start - 1), col);
                Edit::Changed
            }
            "down" if self.multiline => {
                let end = self.line_end(self.caret);
                if end == self.text.len() {
                    return Edit::Ignored;
                }
                let col = self.column(self.caret);
                self.caret = self.at_column(end + 1, col);
                Edit::Changed
            }
            // (Windows reports Space without a key_char)
            "space" => {
                self.all_selected = sel;
                self.insert(" ");
                Edit::Changed
            }
            "tab" if self.multiline => {
                self.all_selected = sel;
                self.insert("    ");
                Edit::Changed
            }
            "escape" => {
                if sel {
                    Edit::Changed
                } else {
                    Edit::Ignored
                }
            }
            _ => match k.key_char.as_ref() {
                Some(ch) if !ch.chars().any(char::is_control) => {
                    self.all_selected = sel;
                    self.insert(ch);
                    Edit::Changed
                }
                _ => {
                    self.all_selected = sel;
                    Edit::Ignored
                }
            },
        }
    }

}

impl Editor {
    /// The text as shown: a caret glyph at the caret when focused, the whole text highlighted when selected.
    fn styled(&self, t: Theme, focused: bool) -> StyledText {
        let shown = if self.secret { "•".repeat(self.text.chars().count().min(64)) } else { self.text.clone() };
        let caret = if self.secret { shown.len() } else { self.caret };
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut s = shown;
        if self.all_selected && !s.is_empty() {
            let mut sel = t.accent;
            sel.a = 0.3;
            highlights.push((0..s.len(), HighlightStyle { background_color: Some(sel.into()), ..Default::default() }));
        }
        if focused && !self.all_selected {
            const CARET: &str = "\u{258F}"; // ▏
            s.insert_str(caret, CARET);
            highlights.push((caret..caret + CARET.len(), HighlightStyle { color: Some(t.brand_a.into()), ..Default::default() }));
        }
        if s.is_empty() {
            s.push(' ');
        }
        StyledText::new(s).with_highlights(highlights)
    }

    pub fn render(&self, id: impl Into<gpui::ElementId>, t: Theme, window: &Window) -> Stateful<Div> {
        let focused = self.focus.is_focused(window);
        let focus = self.focus.clone();
        let empty = self.text.is_empty();
        div()
            .id(id.into())
            .track_focus(&self.focus)
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, _| window.focus(&focus))
            .cursor_text()
            .text_size(px(14.))
            .text_color(t.text)
            .when(self.secret && !empty, |d| d.font_family(MONO))
            .when(!self.multiline, |d| d.whitespace_nowrap().overflow_hidden())
            .child(if empty && !focused {
                div().text_color(t.text3).child(self.hint.clone())
            } else if empty {
                div().relative().child(self.styled(t, focused)).child(div().absolute().left(px(8.)).top_0().text_color(t.text3).child(self.hint.clone()))
            } else {
                div().child(self.styled(t, focused))
            })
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
                .child(div().text_size(px(12.)).text_color(t.text3).child(note.into())),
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
                .min_w(px(0.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .child(div().text_size(px(12.)).text_color(t.text3).overflow_hidden().whitespace_nowrap().text_ellipsis().child(sub.into())),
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
        div()
            .flex()
            .flex_col()
            .max_w(px(420.))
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

    fn key(k: &str, ch: Option<&str>, ctrl: bool, shift: bool) -> Keystroke {
        Keystroke { modifiers: gpui::Modifiers { control: ctrl, shift, ..Default::default() }, key: k.into(), key_char: ch.map(str::to_string) }
    }

    fn ed(multiline: bool) -> TextBuf {
        TextBuf { multiline, max_len: 1000, ..Default::default() }
    }

    #[test]
    fn editing_with_a_caret() {
        let mut e = ed(true);
        let mut copy = None;
        e.key(&key("space", None, false, false), None, &mut copy);
        assert_eq!(e.take(), " ", "space types a space");
        for c in ["h", "é", "y"] {
            assert_eq!(e.key(&key(c, Some(c), false, false), None, &mut copy), Edit::Changed);
        }
        assert_eq!(e.text, "héy");
        e.key(&key("left", None, false, false), None, &mut copy);
        e.key(&key("left", None, false, false), None, &mut copy);
        e.key(&key("backspace", None, false, false), None, &mut copy);
        assert_eq!((e.text.as_str(), e.caret), ("éy", 0));
        e.key(&key("end", None, false, false), None, &mut copy);
        assert_eq!(e.key(&key("enter", None, false, true), None, &mut copy), Edit::Changed, "Shift+Enter breaks the line");
        e.key(&key("v", None, true, false), Some("ab\r\ncd".into()), &mut copy);
        assert_eq!(e.text, "éy\nab\ncd");
        e.key(&key("up", None, false, false), None, &mut copy);
        e.key(&key("home", None, false, false), None, &mut copy);
        e.key(&key("x", Some("x"), false, false), None, &mut copy);
        assert_eq!(e.text, "éy\nxab\ncd");
        assert_eq!(e.key(&key("enter", None, false, false), None, &mut copy), Edit::Submit);
        e.key(&key("a", None, true, false), None, &mut copy);
        e.key(&key("c", None, true, false), None, &mut copy);
        assert_eq!(copy.as_deref(), Some("éy\nxab\ncd"));
        e.key(&key("z", Some("z"), false, false), None, &mut copy);
        assert_eq!(e.text, "z", "typing replaces a select-all");
        e.set("foo bar/baz");
        e.key(&key("backspace", None, true, false), None, &mut copy);
        assert_eq!(e.text, "foo bar/");
        let mut one = ed(false);
        one.key(&key("v", None, true, false), Some("a\nb".into()), &mut copy);
        assert_eq!(one.text, "ab", "a field stays one line");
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
