//! The pure model of a single-line text input: the text, the selection, the
//! IME composition and every edit. It knows nothing of GPUI, so the rules sit
//! under plain unit tests. All offsets are UTF-8 byte offsets on char
//! boundaries, except the `*_utf16` helpers that talk to the platform's IME.

use std::borrow::Cow;
use std::ops::Range;

use crate::text::word;

/// What a password field draws for each char.
pub const BULLET: char = '\u{2022}';

/// Text, selection and composition of one input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputModel {
    text: String,
    selection: Range<usize>,
    /// The caret is at the start of the selection (it was made backwards).
    reversed: bool,
    /// The span an IME is composing, drawn underlined.
    marked: Option<Range<usize>>,
    /// A password: shown as bullets, never copied or cut.
    secret: bool,
}

impl InputModel {
    pub fn new(secret: bool) -> Self {
        Self {
            secret,
            ..Self::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_secret(&self) -> bool {
        self.secret
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// The caret: the moving end of the selection.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    /// Replaces the whole text, puts the caret at the end. Returns whether the
    /// text changed.
    pub fn set_text(&mut self, text: &str) -> bool {
        let text = single_line(text);
        let changed = self.text != text;
        self.text = text.into_owned();
        let end = self.text.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        changed
    }

    // ---- caret and selection ----

    /// Moves the caret to `offset`; with `extend` the selection grows to it.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.snap(offset);
        if extend {
            let anchor = if self.reversed {
                self.selection.end
            } else {
                self.selection.start
            };
            self.selection = anchor.min(offset)..anchor.max(offset);
            self.reversed = offset < anchor;
        } else {
            self.selection = offset..offset;
            self.reversed = false;
        }
    }

    /// One char to the left. A selection without `extend` collapses to its
    /// start instead.
    pub fn left(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            self.move_to(self.selection.start, false);
        } else {
            self.move_to(self.prev_boundary(self.cursor()), extend);
        }
    }

    /// One char to the right. A selection without `extend` collapses to its
    /// end instead.
    pub fn right(&mut self, extend: bool) {
        if !extend && !self.selection.is_empty() {
            self.move_to(self.selection.end, false);
        } else {
            self.move_to(self.next_boundary(self.cursor()), extend);
        }
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    pub fn select_all(&mut self) {
        self.selection = 0..self.text.len();
        self.reversed = false;
    }

    /// Ctrl+Left (Alt on macOS): the caret goes to the start of the word
    /// before it; with `extend` the selection grows to there.
    pub fn word_left(&mut self, extend: bool) {
        self.move_to(self.prev_word_start(self.cursor()), extend);
    }

    /// Ctrl+Right (Alt on macOS): the caret goes to the end of the word
    /// after it; with `extend` the selection grows to there.
    pub fn word_right(&mut self, extend: bool) {
        self.move_to(self.next_word_end(self.cursor()), extend);
    }

    /// The word around `offset`. A password is one word, so a double click
    /// never shows where its words end.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        if self.secret {
            0..self.text.len()
        } else {
            word::word_at(&self.text, offset)
        }
    }

    /// A double click: selects the word around `offset` and returns it.
    pub fn select_word(&mut self, offset: usize) -> Range<usize> {
        let word = self.word_at(offset);
        self.selection = word.clone();
        self.reversed = false;
        word
    }

    /// A drag after a double click: the selection grows by whole words from
    /// `origin`, the word the click selected, to the word around `offset`.
    pub fn select_words_to(&mut self, origin: &Range<usize>, offset: usize) {
        let offset = self.snap(offset);
        let (anchor, head) = word::grow(origin, offset, &self.word_at(offset));
        let (anchor, head) = (self.snap(anchor), self.snap(head));
        self.selection = anchor.min(head)..anchor.max(head);
        self.reversed = head < anchor;
    }

    // ---- edits; each returns whether the text changed ----

    /// Types or pastes `new_text`: it replaces the composition if there is
    /// one, else the selection. Line breaks never get in.
    pub fn insert(&mut self, new_text: &str) -> bool {
        let range = self.marked.clone().unwrap_or_else(|| self.selection());
        self.replace(range, new_text)
    }

    pub fn backspace(&mut self) -> bool {
        if self.selection.is_empty() {
            let prev = self.prev_boundary(self.cursor());
            self.selection = prev..self.cursor();
            self.reversed = false;
        }
        self.insert("")
    }

    pub fn delete(&mut self) -> bool {
        if self.selection.is_empty() {
            let next = self.next_boundary(self.cursor());
            self.selection = self.cursor()..next;
            self.reversed = false;
        }
        self.insert("")
    }

    /// Ctrl+Backspace (Alt on macOS): removes the selection, else back to
    /// the start of the word before the caret.
    pub fn delete_word_left(&mut self) -> bool {
        if self.selection.is_empty() {
            let cursor = self.cursor();
            self.selection = self.prev_word_start(cursor)..cursor;
            self.reversed = false;
        }
        self.insert("")
    }

    /// Ctrl+Delete (Alt on macOS): removes the selection, else on to the
    /// end of the word after the caret.
    pub fn delete_word_right(&mut self) -> bool {
        if self.selection.is_empty() {
            let cursor = self.cursor();
            self.selection = cursor..self.next_word_end(cursor);
            self.reversed = false;
        }
        self.insert("")
    }

    // ---- clipboard ----

    /// The selected text for the clipboard. A password gives `None`, and so
    /// does an empty selection.
    pub fn copy(&self) -> Option<String> {
        if self.secret || self.selection.is_empty() {
            return None;
        }
        Some(self.text[self.selection.clone()].to_owned())
    }

    /// What Ctrl+C does in this field: copy the selection, do nothing (a
    /// password never copies), or pass the key on to whatever else is
    /// selected when this field selects nothing.
    pub fn copy_outcome(&self) -> CopyOutcome {
        match self.copy() {
            Some(text) => CopyOutcome::Text(text),
            None if self.selection.is_empty() => CopyOutcome::Pass,
            None => CopyOutcome::Withheld,
        }
    }

    /// Like `copy`, then removes the selection. A password is left alone.
    pub fn cut(&mut self) -> Option<String> {
        let copied = self.copy()?;
        self.insert("");
        Some(copied)
    }

    // ---- IME (UTF-16 ranges, as the platforms speak) ----

    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text
            .char_indices()
            .take_while(|(i, _)| *i < offset)
            .map(|(_, c)| c.len_utf16())
            .sum()
    }

    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        for (i, c) in self.text.char_indices() {
            if utf16 >= offset {
                return i;
            }
            utf16 += c.len_utf16();
        }
        self.text.len()
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    pub fn len_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }

    /// Commits `new_text` over `range` (UTF-16), over the composition, or over
    /// the selection, in that order of preference.
    pub fn replace_utf16(&mut self, range: Option<Range<usize>>, new_text: &str) -> bool {
        let range = range
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.replace(range, new_text)
    }

    /// Starts or updates a composition: `new_text` replaces the range and is
    /// marked; `selected` (UTF-16, relative to the new text) places the caret.
    pub fn replace_and_mark_utf16(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        selected: Option<Range<usize>>,
    ) -> bool {
        let range = range
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let changed = self.replace(range.clone(), new_text);
        let start = self.snap(range.start);
        let inserted = single_line(new_text);
        let end = start + inserted.len();
        self.marked = (!inserted.is_empty()).then_some(start..end);
        if let Some(sel) = selected {
            let base = self.offset_to_utf16(start);
            let len = inserted.encode_utf16().count();
            let from = self.offset_from_utf16(base + sel.start.min(len));
            let to = self.offset_from_utf16(base + sel.end.min(len));
            self.selection = from.min(to)..from.max(to);
            self.reversed = false;
        }
        changed
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Moves the selection to a UTF-16 range the IME asked for.
    pub fn select_utf16(&mut self, range: &Range<usize>) {
        let range = self.range_from_utf16(range);
        self.selection = range;
        self.reversed = false;
    }

    // ---- display ----

    /// What is drawn: the text, or a bullet per char for a password.
    pub fn display(&self) -> Cow<'_, str> {
        if self.secret {
            Cow::Owned(BULLET.to_string().repeat(self.text.chars().count()))
        } else {
            Cow::Borrowed(&self.text)
        }
    }

    /// A byte offset in the text, as a byte offset in `display()`.
    pub fn to_display_offset(&self, offset: usize) -> usize {
        if self.secret {
            self.text[..self.snap(offset)].chars().count() * BULLET.len_utf8()
        } else {
            offset
        }
    }

    /// A byte offset in `display()`, as a byte offset in the text.
    pub fn from_display_offset(&self, offset: usize) -> usize {
        if self.secret {
            let chars = offset / BULLET.len_utf8();
            self.text
                .char_indices()
                .nth(chars)
                .map_or(self.text.len(), |(i, _)| i)
        } else {
            self.snap(offset)
        }
    }

    // ---- internals ----

    fn replace(&mut self, range: Range<usize>, new_text: &str) -> bool {
        let start = self.snap(range.start);
        let end = self.snap(range.end).max(start);
        let new_text = single_line(new_text);
        let changed = self.text[start..end] != *new_text;
        self.text.replace_range(start..end, &new_text);
        let caret = start + new_text.len();
        self.selection = caret..caret;
        self.reversed = false;
        self.marked = None;
        changed
    }

    /// Clamps to the text and moves left to a char boundary.
    fn snap(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// Word motion never shows where the words of a password end: it is
    /// one word.
    fn prev_word_start(&self, offset: usize) -> usize {
        if self.secret {
            0
        } else {
            word::prev_word_start(&self.text, offset)
        }
    }

    fn next_word_end(&self, offset: usize) -> usize {
        if self.secret {
            self.text.len()
        } else {
            word::next_word_end(&self.text, offset)
        }
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        self.text[..self.snap(offset)]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = self.snap(offset);
        self.text[offset..]
            .chars()
            .next()
            .map_or(offset, |c| offset + c.len_utf8())
    }
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Makes `text` fit one line: line breaks at either end go, every run of them
/// inside becomes one space (so `"a\r\nb\n"` pastes as `"a b"`).
pub fn single_line(text: &str) -> Cow<'_, str> {
    if !text.contains(is_line_break) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut pending_break = false;
    for c in text.trim_matches(is_line_break).chars() {
        if is_line_break(c) {
            pending_break = true;
        } else {
            if pending_break {
                out.push(' ');
                pending_break = false;
            }
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// The result of Ctrl+C in a field, see [`InputModel::copy_outcome`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyOutcome {
    Text(String),
    /// A selected password: nothing is copied and nothing else is either.
    Withheld,
    /// An empty selection: the key goes on to the selectable texts.
    Pass,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(text: &str) -> InputModel {
        let mut m = InputModel::new(false);
        m.set_text(text);
        m
    }

    #[test]
    fn typing_goes_at_the_caret() {
        let mut m = InputModel::new(false);
        assert!(m.insert("ab"));
        m.left(false);
        m.insert("X");
        assert_eq!(m.text(), "aXb");
        assert_eq!(m.selection(), 2..2);
    }

    #[test]
    fn typing_over_a_selection_replaces_it() {
        let mut m = model("hello world");
        m.move_to(6, false);
        m.end(true);
        assert_eq!(m.selection(), 6..11);
        m.insert("there");
        assert_eq!(m.text(), "hello there");
        assert_eq!(m.selection(), 11..11);
    }

    #[test]
    fn typing_the_same_text_over_itself_is_no_change() {
        let mut m = model("abc");
        m.select_all();
        assert!(!m.insert("abc"));
    }

    #[test]
    fn backspace_removes_a_whole_cyrillic_letter() {
        let mut m = model("при");
        assert!(m.backspace());
        assert_eq!(m.text(), "пр");
        m.left(false);
        assert!(m.backspace());
        assert_eq!(m.text(), "р");
        assert_eq!(m.selection(), 0..0);
        assert!(!m.backspace());
    }

    #[test]
    fn delete_removes_a_whole_cyrillic_letter() {
        let mut m = model("при");
        m.home(false);
        assert!(m.delete());
        assert_eq!(m.text(), "ри");
        m.end(false);
        assert!(!m.delete());
        assert_eq!(m.text(), "ри");
    }

    #[test]
    fn backspace_and_delete_remove_a_selection_first() {
        let mut m = model("абвгд");
        m.move_to(2, false);
        m.move_to(8, true);
        assert!(m.backspace());
        assert_eq!(m.text(), "ад");
        assert_eq!(m.selection(), 2..2);
        m.select_all();
        assert!(m.delete());
        assert_eq!(m.text(), "");
    }

    #[test]
    fn moving_steps_by_chars_and_collapses_selections() {
        let mut m = model("аб");
        m.left(false);
        assert_eq!(m.cursor(), 2);
        m.left(false);
        m.left(false);
        assert_eq!(m.cursor(), 0);
        m.right(false);
        assert_eq!(m.cursor(), 2);
        m.right(false);
        m.right(false);
        assert_eq!(m.cursor(), 4);

        m.select_all();
        m.left(false);
        assert_eq!(m.selection(), 0..0);
        m.select_all();
        m.right(false);
        assert_eq!(m.selection(), 4..4);
    }

    #[test]
    fn shift_moves_grow_the_selection_either_way() {
        let mut m = model("abcd");
        m.move_to(2, false);
        m.right(true);
        m.right(true);
        assert_eq!(m.selection(), 2..4);
        assert!(!m.is_reversed());
        m.left(true);
        m.left(true);
        m.left(true);
        assert_eq!(m.selection(), 1..2);
        assert!(m.is_reversed());
        assert_eq!(m.cursor(), 1);
        m.home(true);
        assert_eq!(m.selection(), 0..2);
        m.end(true);
        assert_eq!(m.selection(), 2..4);
    }

    #[test]
    fn select_all_selects_everything() {
        let mut m = model("привет");
        m.home(false);
        m.select_all();
        assert_eq!(m.selection(), 0..12);
        assert_eq!(m.copy().as_deref(), Some("привет"));
    }

    #[test]
    fn a_double_click_selects_the_word() {
        let mut m = model("Ник или почта");
        assert_eq!(m.select_word(9), 7..13);
        assert_eq!(m.selection(), 7..13);
        assert!(!m.is_reversed());
        assert_eq!(m.copy().as_deref(), Some("или"));
    }

    #[test]
    fn a_password_is_one_word() {
        let mut m = InputModel::new(true);
        m.insert("my secret pass");
        assert_eq!(m.word_at(4), 0..14);
        assert_eq!(m.select_word(4), 0..14);
        m.select_words_to(&(0..14), 2);
        assert_eq!(m.selection(), 0..14);
    }

    #[test]
    fn a_drag_after_a_double_click_grows_by_whole_words() {
        let mut m = model("one two three");
        let origin = m.select_word(5);
        assert_eq!(origin, 4..7);
        m.select_words_to(&origin, 10);
        assert_eq!(m.selection(), 4..13);
        assert!(!m.is_reversed());
        m.select_words_to(&origin, 1);
        assert_eq!(m.selection(), 0..7);
        assert!(m.is_reversed());
        assert_eq!(m.cursor(), 0);
        m.select_words_to(&origin, 6);
        assert_eq!(m.selection(), 4..7);
    }

    #[test]
    fn word_motion_moves_and_selects_by_words() {
        let mut m = model("Ник или почта");
        m.word_left(false);
        assert_eq!(m.selection(), 14..14);
        m.word_left(true);
        assert_eq!(m.selection(), 7..14);
        assert!(m.is_reversed());
        m.word_right(false);
        assert_eq!(m.selection(), 13..13);
        m.home(false);
        m.word_right(true);
        assert_eq!(m.selection(), 0..6);
        m.word_right(true);
        assert_eq!(m.selection(), 0..13);
    }

    #[test]
    fn word_deletion_removes_to_the_word_edge_or_the_selection() {
        let mut m = model("user@mail.ru");
        assert!(m.delete_word_left());
        assert_eq!(m.text(), "user@mail.");
        assert!(m.delete_word_left());
        assert_eq!(m.text(), "user@mail");
        m.home(false);
        assert!(m.delete_word_right());
        assert_eq!(m.text(), "@mail");
        m.end(false);
        assert!(!m.delete_word_right());
        m.move_to(1, false);
        m.end(true);
        assert!(m.delete_word_left());
        assert_eq!(m.text(), "@");
        assert_eq!(m.selection(), 1..1);
    }

    #[test]
    fn word_motion_takes_a_password_as_one_word() {
        let mut m = InputModel::new(true);
        m.insert("my secret pass");
        m.word_left(false);
        assert_eq!(m.cursor(), 0);
        m.word_right(true);
        assert_eq!(m.selection(), 0..14);
        m.move_to(9, false);
        assert!(m.delete_word_right());
        assert_eq!(m.text(), "my secret");
        assert!(m.delete_word_left());
        assert_eq!(m.text(), "");
    }

    #[test]
    fn pasting_multi_line_text_gives_one_line() {
        let mut m = InputModel::new(false);
        m.insert("one\ntwo\r\nthree\n");
        assert_eq!(m.text(), "one two three");
        m.set_text("\r\nx\n\ny");
        assert_eq!(m.text(), "x y");
        assert_eq!(single_line("plain"), "plain");
    }

    #[test]
    fn a_password_copy_gives_none() {
        let mut m = InputModel::new(true);
        m.insert("hunter2");
        m.select_all();
        assert_eq!(m.copy(), None);
        assert_eq!(m.cut(), None);
        assert_eq!(m.text(), "hunter2");
    }

    #[test]
    fn an_empty_selection_passes_the_copy_on() {
        let mut m = model("hello");
        assert_eq!(m.copy_outcome(), CopyOutcome::Pass);
        m.select_all();
        assert_eq!(m.copy_outcome(), CopyOutcome::Text("hello".to_owned()));
        let mut empty = InputModel::new(false);
        empty.select_all();
        assert_eq!(empty.copy_outcome(), CopyOutcome::Pass);
    }

    #[test]
    fn a_selected_password_keeps_the_copy_to_itself() {
        let mut m = InputModel::new(true);
        m.insert("hunter2");
        assert_eq!(m.copy_outcome(), CopyOutcome::Pass);
        m.select_all();
        assert_eq!(m.copy_outcome(), CopyOutcome::Withheld);
    }

    #[test]
    fn cut_copies_and_removes() {
        let mut m = model("hello world");
        m.move_to(5, false);
        m.end(true);
        assert_eq!(m.cut().as_deref(), Some(" world"));
        assert_eq!(m.text(), "hello");
        assert_eq!(m.cut(), None);
    }

    #[test]
    fn utf16_offsets_follow_surrogate_pairs() {
        let m = model("a😀б");
        assert_eq!(m.len_utf16(), 4);
        assert_eq!(m.offset_to_utf16(1), 1);
        assert_eq!(m.offset_to_utf16(5), 3);
        assert_eq!(m.offset_from_utf16(3), 5);
        assert_eq!(m.offset_from_utf16(99), m.text().len());
        assert_eq!(m.range_from_utf16(&(1..3)), 1..5);
    }

    #[test]
    fn composition_is_replaced_then_committed() {
        let mut m = model("ab");
        m.move_to(1, false);
        m.replace_and_mark_utf16(None, "ни", Some(2..2));
        assert_eq!(m.text(), "aниb");
        assert_eq!(m.marked(), Some(1..5));
        assert_eq!(m.selection(), 5..5);
        m.replace_and_mark_utf16(None, "нид", None);
        assert_eq!(m.text(), "aнидb");
        assert_eq!(m.marked(), Some(1..7));
        m.replace_utf16(None, "ног");
        assert_eq!(m.text(), "aногb");
        assert_eq!(m.marked(), None);
        assert_eq!(m.selection(), 7..7);
    }

    #[test]
    fn an_empty_composition_is_dropped() {
        let mut m = model("ab");
        m.replace_and_mark_utf16(None, "x", None);
        assert!(m.marked().is_some());
        m.replace_and_mark_utf16(None, "", None);
        assert_eq!(m.marked(), None);
        assert_eq!(m.text(), "ab");
    }

    #[test]
    fn ime_replaces_an_explicit_range() {
        let mut m = model("привет");
        m.replace_utf16(Some(0..3), "ПРИ");
        assert_eq!(m.text(), "ПРИвет");
    }

    #[test]
    fn a_password_is_drawn_as_bullets() {
        let mut m = InputModel::new(true);
        m.insert("пароль");
        assert_eq!(m.display(), "••••••");
        assert_eq!(m.to_display_offset(4), 6);
        assert_eq!(m.from_display_offset(6), 4);
        assert_eq!(m.from_display_offset(99), m.text().len());
        let plain = model("abc");
        assert_eq!(plain.display(), "abc");
        assert_eq!(plain.to_display_offset(2), 2);
    }

    #[test]
    fn offsets_inside_a_char_snap_back() {
        let mut m = model("аб");
        m.move_to(1, false);
        assert_eq!(m.cursor(), 0);
        m.move_to(100, false);
        assert_eq!(m.cursor(), 4);
    }

    #[test]
    fn set_text_reports_a_change_and_resets_the_state() {
        let mut m = model("abc");
        m.select_all();
        assert!(!m.set_text("abc"));
        assert!(m.set_text(""));
        assert_eq!(m.selection(), 0..0);
        assert_eq!(m.marked(), None);
    }
}
