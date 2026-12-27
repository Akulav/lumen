//! Typed text: the system hands over finished characters (`EntityInputHandler`), so Caps Lock, AltGr, dead keys and input
//! methods all work. Keys that aren't characters (arrows, Enter, Ctrl+…) go through `Lumen::on_key`.

use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use super::app::Lumen;

impl Lumen {
    fn type_text(&mut self, range: Option<Range<usize>>, text: &str, mark: Option<Option<Range<usize>>>, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_mouse();
        let Some((which, e)) = self.focused_editor(window) else { return };
        let before = e.text.clone();
        let range = range.map(|r| e.range_from_utf16(r));
        let marking = mark.is_some();
        e.input(range, text, marking, mark.flatten());
        let changed = e.text != before;
        self.composing = e.marked.clone().map(|r| e.to_utf16(r));
        if changed {
            self.text_changed(which);
        }
        cx.notify();
    }
}

impl EntityInputHandler for Lumen {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, window: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let (_, e) = self.focused_editor(window)?;
        if e.secret {
            return None;
        }
        let r = e.range_from_utf16(range);
        *adjusted = Some(e.to_utf16(r.clone()));
        Some(e.text[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, window: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let (_, e) = self.focused_editor(window)?;
        let r = e.selection().unwrap_or(e.caret..e.caret);
        Some(UTF16Selection { range: e.to_utf16(r), reversed: e.anchor.is_some_and(|a| a > e.caret) })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.clone()
    }

    fn unmark_text(&mut self, window: &mut Window, _: &mut Context<Self>) {
        self.composing = None;
        if let Some((_, e)) = self.focused_editor(window) {
            e.marked = None;
        }
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.type_text(range, text, None, window, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        self.type_text(range, text, Some(selected), window, cx);
    }

    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, window: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let (_, e) = self.focused_editor(window)?;
        let at = e.range_from_utf16(range).start;
        e.place(at)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
