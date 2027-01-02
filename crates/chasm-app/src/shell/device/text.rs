//! The Mac's text input for the device: layouts, dead keys, input methods
//! and dictation.
//!
//! The device's own field isn't the Mac's to edit, so the platform edits a
//! document that holds only the text being composed. The pane shows it over
//! the device until it is done, and then the device gets all of it at once.

use std::ops::Range;

use gpui::{App, Bounds, ClipboardItem, InputHandler, Pixels, UTF16Selection, WeakEntity, Window};

use super::DevicePane;

/// Text an input method is composing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Preedit {
    pub text: String,
    /// The input method's selection in `text`, in UTF-16 units.
    pub selected: Range<usize>,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The byte offset of the UTF-16 offset `at` in `text`, clamped to it.
pub(super) fn byte_offset(text: &str, at: usize) -> usize {
    let mut passed = 0;
    for (i, c) in text.char_indices() {
        if passed >= at {
            return i;
        }
        passed += c.len_utf16();
    }
    text.len()
}

/// `text` with its UTF-16 `range` replaced by `with`, and where `with`
/// starts.
fn splice(text: &str, range: Range<usize>, with: &str) -> (String, usize) {
    let start = byte_offset(text, range.start);
    let end = byte_offset(text, range.end).max(start);
    let out = [&text[..start], with, &text[end..]].concat();
    (out, units(&text[..start]))
}

pub(super) struct DeviceInput {
    pub pane: WeakEntity<DevicePane>,
    /// Where the composed text is shown, for the candidates beside it.
    pub at: Bounds<Pixels>,
}

impl DeviceInput {
    fn preedit(&self, cx: &App) -> Option<Preedit> {
        self.pane.upgrade()?.read(cx).preedit.clone()
    }
}

impl InputHandler for DeviceInput {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.preedit(cx).map_or(0..0, |p| p.selected),
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.preedit(cx).map(|p| 0..units(&p.text))
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        let text = self.preedit(cx)?.text;
        let (start, end) = (
            byte_offset(&text, range.start),
            byte_offset(&text, range.end),
        );
        let whole = units(&text[..start]) == range.start && units(&text[..end]) == range.end;
        (whole && start <= end).then(|| text[start..end].to_owned())
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut App,
    ) {
        // A range edits what is composed, all of which is then entered.
        let text = match (range, self.preedit(cx)) {
            (Some(range), Some(preedit)) => splice(&preedit.text, range, text).0,
            _ => text.to_owned(),
        };
        let _ = (self.pane).update(cx, |pane, cx| pane.insert_text(&text, cx));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) {
        let end = units(text);
        let selected = selected.unwrap_or(end..end);
        let (text, offset) = match (range, self.preedit(cx)) {
            (Some(range), Some(preedit)) => splice(&preedit.text, range, text),
            _ => (text.to_owned(), 0),
        };
        let len = units(&text);
        let start = (selected.start + offset).min(len);
        let selected = start..(selected.end + offset).clamp(start, len);
        let preedit = (!text.is_empty()).then_some(Preedit { text, selected });
        let _ = self.pane.update(cx, |pane, cx| {
            if !pane.has_control() {
                return;
            }
            pane.preedit = preedit;
            cx.notify();
        });
    }

    // Unmarking keeps the composed text: it is entered.
    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        if let Some(preedit) = self.preedit(cx) {
            let _ = (self.pane).update(cx, |pane, cx| pane.insert_text(&preedit.text, cx));
        }
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut App) {
        if let Some(text) = item.text() {
            let _ = (self.pane).update(cx, |pane, cx| pane.insert_text(&text, cx));
        }
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        Some(self.at)
    }

    fn character_index_for_point(
        &mut self,
        _: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }

    // A held key repeats instead of offering accents, which would replace a
    // letter the device already has.
    fn apple_press_and_hold_enabled(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_in_utf16_units() {
        assert_eq!(splice("かな", 1..2, "字"), ("か字".into(), 1));
        assert_eq!(splice("a😀b", 1..3, "x"), ("axb".into(), 1));
        assert_eq!(splice("ab", 5..9, "c"), ("abc".into(), 2));
        assert_eq!(byte_offset("a愛😀b", 2), 4);
    }
}
