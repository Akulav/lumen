//! Selecting text in the conversation with the mouse. GPUI's text can't be selected by itself, so every piece of
//! text in the thread (a paragraph, a list item, a table cell, a code block…) registers here while it is drawn, in
//! reading order; one overlay over the thread follows the mouse and paints the selection, also across messages.
//! Ends are kept as (piece, byte), so a selection stays on its words while a reply grows or the thread scrolls.

use gpui::{canvas, fill, point, prelude::*, px, size, AnyElement, Bounds, DispatchPhase, HighlightStyle, HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, ScrollHandle, SharedString, StyledText, TextLayout};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

/// What stands before a piece when it is copied together with the one above it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gap {
    Paragraph,
    Line,
    Cell,
}

struct Piece {
    key: SharedString,
    text: SharedString,
    /// a list item's marker, copied when the item is selected from its start
    marker: String,
    gap: Gap,
    layout: TextLayout,
}

#[derive(Clone, PartialEq, Debug)]
struct End {
    key: SharedString,
    at: usize,
}

#[derive(Default)]
struct State {
    pieces: RefCell<Vec<Piece>>,
    /// where the selection began and where it is now
    ends: RefCell<Option<(End, End)>>,
    /// the button is down: where it went down, until the mouse has really moved
    pressed: Cell<Option<Point<Pixels>>>,
    dragging: Cell<bool>,
}

#[derive(Clone, Default)]
pub struct Selection(Rc<State>);

impl Selection {
    /// A new frame: the pieces register again.
    pub fn begin(&self) {
        self.0.pieces.borrow_mut().clear();
    }

    pub fn dragging(&self) -> bool {
        self.0.dragging.get()
    }

    pub fn is_empty(&self) -> bool {
        self.0.ends.borrow().as_ref().is_none_or(|(a, b)| a == b)
    }

    /// Makes `text` selectable; `key` must be unique in the thread and the same in every frame.
    pub fn styled(&self, key: impl Into<SharedString>, text: impl Into<SharedString>, gap: Gap, marker: &str, highlights: Vec<(Range<usize>, HighlightStyle)>) -> StyledText {
        let text = text.into();
        // (bold with code or a link inside overlaps, and overlapping ranges garble the styles: one style per piece)
        let styled = StyledText::new(text.clone()).with_highlights(gpui::combine_highlights(highlights, []));
        self.0.pieces.borrow_mut().push(Piece { key: key.into(), text, marker: marker.to_string(), gap, layout: styled.layout().clone() });
        styled
    }

    /// Plain selectable text.
    pub fn text(&self, key: impl Into<SharedString>, text: impl Into<SharedString>) -> AnyElement {
        gpui::div().w_full().min_w(px(0.)).cursor_text().child(self.styled(key, text, Gap::Paragraph, "", Vec::new())).into_any_element()
    }

    /// The selected part of each piece it touches: (piece, bytes).
    fn parts(&self) -> Vec<(usize, Range<usize>)> {
        let pieces = self.0.pieces.borrow();
        let ends = self.0.ends.borrow();
        let Some((a, b)) = ends.as_ref() else { return Vec::new() };
        let find = |e: &End| pieces.iter().position(|p| p.key == e.key).map(|i| (i, pieces[i].text.floor_char_boundary(e.at)));
        let (Some(a), Some(b)) = (find(a), find(b)) else { return Vec::new() };
        let (from, to) = if a <= b { (a, b) } else { (b, a) };
        (from.0..=to.0)
            .map(|i| (i, if i == from.0 { from.1 } else { 0 }..if i == to.0 { to.1 } else { pieces[i].text.len() }))
            .filter(|(_, r)| !r.is_empty())
            .collect()
    }

    /// The selected text, as it reads.
    pub fn selected(&self) -> Option<String> {
        let parts = self.parts();
        let pieces = self.0.pieces.borrow();
        let mut out = String::new();
        for (n, (i, r)) in parts.iter().enumerate() {
            let p = &pieces[*i];
            if n > 0 {
                out.push_str(match p.gap {
                    Gap::Paragraph => "\n\n",
                    Gap::Line => "\n",
                    Gap::Cell => "\t",
                });
            }
            if parts.len() > 1 && r.start == 0 && !p.marker.is_empty() {
                out.push_str(&p.marker);
                out.push(' ');
            }
            out.push_str(&p.text[r.clone()]);
        }
        (!out.is_empty()).then_some(out)
    }

    /// The place in the text nearest to the mouse.
    fn nearest(&self, at: Point<Pixels>) -> Option<End> {
        let pieces = self.0.pieces.borrow();
        let away = |v: Pixels, from: Pixels, to: Pixels| f32::from(if v < from { from - v } else if v > to { v - to } else { px(0.) });
        let (p, _) = pieces
            .iter()
            .map(|p| {
                let b = p.layout.bounds();
                // (the line first, then the nearest text on it)
                (p, (away(at.y, b.top(), b.bottom()), away(at.x, b.left(), b.right())))
            })
            .min_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))?;
        let i = p.layout.index_for_position(at).unwrap_or_else(|i| i);
        Some(End { key: p.key.clone(), at: p.text.floor_char_boundary(i) })
    }

    fn select(&self, key: &SharedString, r: Range<usize>) {
        *self.0.ends.borrow_mut() = Some((End { key: key.clone(), at: r.start }, End { key: key.clone(), at: r.end }));
    }

    fn down(&self, ev: &MouseDownEvent) {
        self.0.pressed.set(None);
        self.0.dragging.set(false);
        let Some(end) = self.nearest(ev.position) else { return };
        let text = self.0.pieces.borrow().iter().find(|p| p.key == end.key).filter(|p| p.layout.bounds().contains(&ev.position)).map(|p| p.text.clone());
        match (ev.click_count, text) {
            (2, Some(text)) => return self.select(&end.key, word(&text, end.at)),
            (n, Some(text)) if n > 2 => return self.select(&end.key, 0..text.len()),
            _ => {}
        }
        let mut ends = self.0.ends.borrow_mut();
        *ends = match ends.take() {
            Some((from, _)) if ev.modifiers.shift => Some((from, end)),
            _ => Some((end.clone(), end)),
        };
        self.0.pressed.set(Some(ev.position));
    }

    fn drag(&self, at: Point<Pixels>) {
        if let (Some(end), Some((_, to))) = (self.nearest(at), self.0.ends.borrow_mut().as_mut()) {
            *to = end;
        }
    }

    /// Goes over the thread's content, as its last child: listens to the mouse and paints the selection.
    pub fn overlay(&self, scroll: ScrollHandle, color: Rgba) -> impl IntoElement {
        let sel = self.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                for (i, r) in sel.parts() {
                    for b in rows(&sel.0.pieces.borrow()[i].layout, r) {
                        window.paint_quad(fill(b, color));
                    }
                }
                // dragged past the top or the bottom: scroll there
                if sel.dragging() {
                    let (view, at) = (scroll.bounds(), window.mouse_position());
                    let past = if at.y < view.top() { at.y - view.top() } else if at.y > view.bottom() { at.y - view.bottom() } else { px(0.) };
                    if past != px(0.) {
                        let old = scroll.offset();
                        let y = (old.y - px((f32::from(past) * 0.25).clamp(-30., 30.))).clamp(-scroll.max_offset().height, px(0.));
                        if y != old.y {
                            scroll.set_offset(point(old.x, y));
                            sel.drag(at);
                            window.request_animation_frame();
                        }
                    }
                }
                let s = sel.clone();
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left && hitbox.is_hovered(window) {
                        s.down(ev);
                        window.refresh();
                    }
                });
                let s = sel.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _| {
                    let Some(from) = s.0.pressed.get().filter(|_| phase == DispatchPhase::Bubble) else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        s.0.pressed.set(None);
                        s.0.dragging.set(false);
                        return;
                    }
                    let far = |a: Pixels, b: Pixels| f32::from(a - b).abs() > 3.;
                    if s.dragging() || far(ev.position.x, from.x) || far(ev.position.y, from.y) {
                        s.0.dragging.set(true);
                        s.drag(ev.position);
                        window.refresh();
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| {
                    sel.0.pressed.set(None);
                    sel.0.dragging.set(false);
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

/// The word (or run of signs, or space) around byte `at`.
fn word(text: &str, at: usize) -> Range<usize> {
    let kind = |c: char| if c.is_alphanumeric() || c == '_' { 0 } else if c.is_whitespace() { 1 } else { 2 };
    let Some(k) = text[at..].chars().next().or(text[..at].chars().next_back()).map(kind) else { return at..at };
    let from = text[..at].char_indices().rev().take_while(|(_, c)| kind(*c) == k).last().map_or(at, |(i, _)| i);
    let to = text[at..].char_indices().find(|(_, c)| kind(*c) != k).map_or(text.len(), |(i, _)| at + i);
    from..to
}

/// The rectangles behind bytes `r` of a laid out text: a part of its first and last row, all of those between.
fn rows(layout: &TextLayout, r: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (Some(a), Some(b)) = (layout.position_for_index(r.start), layout.position_for_index(r.end)) else { return Vec::new() };
    let (all, lh) = (layout.bounds(), layout.line_height());
    let rect = |x0: Pixels, y: Pixels, x1: Pixels, h: Pixels| Bounds::new(point(x0, y), size(x1 - x0, h));
    if b.y - a.y < lh * 0.5 {
        return vec![rect(a.x, a.y, b.x, lh)];
    }
    let mut out = vec![rect(a.x, a.y, all.right(), lh)];
    if b.y - a.y > lh * 1.5 {
        out.push(rect(all.left(), a.y + lh, all.right(), b.y - a.y - lh));
    }
    out.push(rect(all.left(), b.y, b.x, lh));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_what_is_selected() {
        let s = Selection::default();
        for (key, text, gap, marker) in [("a", "First ănd second", Gap::Paragraph, ""), ("b", "one", Gap::Line, "•"), ("c", "two", Gap::Line, "•"), ("d", "x", Gap::Paragraph, ""), ("e", "y", Gap::Cell, "")] {
            s.styled(key, text, gap, marker, Vec::new());
        }
        assert!(s.is_empty() && s.selected().is_none());
        let end = |key: &'static str, at| End { key: key.into(), at };
        let set = |a, b| *s.0.ends.borrow_mut() = Some((a, b));
        set(end("a", 6), end("c", 2));
        assert_eq!(s.selected().unwrap(), "ănd second\n• one\n• tw");
        // dragged upwards, it is the same text
        set(end("c", 2), end("a", 6));
        assert_eq!(s.selected().unwrap(), "ănd second\n• one\n• tw");
        // the middle of a letter, and an end past the text
        set(end("a", 7), end("a", 999));
        assert_eq!(s.selected().unwrap(), "ănd second");
        set(end("d", 0), end("e", 1));
        assert_eq!(s.selected().unwrap(), "x\ty");
        // one list item alone comes without its marker; a message that is gone selects nothing
        set(end("b", 0), end("b", 3));
        assert_eq!(s.selected().unwrap(), "one");
        set(end("b", 0), end("gone", 3));
        assert!(s.selected().is_none());
    }

    #[test]
    fn a_double_click_takes_the_word() {
        let t = "let țara_mea = 5;";
        let at = |s: &str| t.find(s).unwrap();
        assert_eq!(&t[word(t, at("ara"))], "țara_mea");
        assert_eq!(&t[word(t, at("5"))], "5");
        assert_eq!(&t[word(t, t.len())], ";");
        assert_eq!(word("", 0), 0..0);
    }
}
