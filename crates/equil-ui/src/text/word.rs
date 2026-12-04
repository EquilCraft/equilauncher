//! Words, shared by the text input and the selectable text: the class of a
//! char, the word a double click selects, word motion (Ctrl+arrows, Alt on
//! macOS), and how a drag after a double or triple click grows by whole
//! units. All offsets are UTF-8 byte offsets; one inside a char is floored
//! to its start.

use std::ops::Range;

/// The class of a char. A word is a run of chars of one class; the order
/// says which one a double click between two classes takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Whitespace,
    /// Any other char, so `@` and `.` split `user@mail.ru`.
    Punctuation,
    /// Letters and digits of any script, and `_`.
    Word,
}

pub fn class(c: char) -> Class {
    if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else if c.is_whitespace() {
        Class::Whitespace
    } else {
        Class::Punctuation
    }
}

/// The word around `offset`: the run of one class that holds the char
/// before or after it, the higher class of the two (a word, then
/// punctuation, then whitespace), so a click at the edge of a word takes the
/// word. Empty only for an empty text.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let at = floor(text, offset);
    let before = text[..at].chars().next_back().map(class);
    let after = text[at..].chars().next().map(class);
    let Some(kind) = before.max(after) else {
        return at..at;
    };
    let back: usize = text[..at]
        .chars()
        .rev()
        .take_while(|c| class(*c) == kind)
        .map(char::len_utf8)
        .sum();
    let ahead: usize = text[at..]
        .chars()
        .take_while(|c| class(*c) == kind)
        .map(char::len_utf8)
        .sum();
    at - back..at + ahead
}

/// Where Ctrl+Left goes from `offset`: back over whitespace, then to the
/// start of the run before it.
pub fn prev_word_start(text: &str, offset: usize) -> usize {
    let mut at = floor(text, offset);
    let mut kind = None;
    for (i, c) in text[..at].char_indices().rev() {
        let this = class(c);
        match kind {
            None if this == Class::Whitespace => {}
            None => kind = Some(this),
            Some(kind) if kind != this => break,
            Some(_) => {}
        }
        at = i;
    }
    at
}

/// Where Ctrl+Right goes from `offset`: on over whitespace, then to the end
/// of the run after it.
pub fn next_word_end(text: &str, offset: usize) -> usize {
    let start = floor(text, offset);
    let mut at = start;
    let mut kind = None;
    for c in text[start..].chars() {
        let this = class(c);
        match kind {
            None if this == Class::Whitespace => {}
            None => kind = Some(this),
            Some(kind) if kind != this => break,
            Some(_) => {}
        }
        at += c.len_utf8();
    }
    at
}

/// The anchor and the head of a selection that a drag grows by whole units
/// (words, or whole texts): `origin` is the unit the press selected, `head`
/// where the pointer is and `unit` the unit around it. Inside the origin
/// the origin stays selected; before it the selection runs from the start
/// of `unit` to the origin's end, after it from the origin's start to the
/// end of `unit`.
pub fn grow<T: Ord + Copy>(origin: &Range<T>, head: T, unit: &Range<T>) -> (T, T) {
    if head < origin.start {
        (origin.end, unit.start)
    } else if head > origin.end {
        (origin.start, unit.end)
    } else {
        (origin.start, origin.end)
    }
}

/// Clamps `offset` to the text and floors it to a char boundary.
fn floor(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, offset: usize) -> &str {
        &text[word_at(text, offset)]
    }

    #[test]
    fn letters_digits_and_underscores_are_words_in_any_script() {
        assert_eq!(class('a'), Class::Word);
        assert_eq!(class('Ж'), Class::Word);
        assert_eq!(class('7'), Class::Word);
        assert_eq!(class('_'), Class::Word);
        assert_eq!(class(' '), Class::Whitespace);
        assert_eq!(class('\u{a0}'), Class::Whitespace);
        assert_eq!(class('@'), Class::Punctuation);
        assert_eq!(class('.'), Class::Punctuation);
        assert_eq!(class('«'), Class::Punctuation);
    }

    #[test]
    fn a_cyrillic_word_is_selected_whole() {
        // Each Cyrillic letter is two bytes: «Ник» is 0..6, «или» 7..13,
        // «почта» 14..24.
        let text = "Ник или почта";
        assert_eq!(word(text, 2), "Ник");
        assert_eq!(word(text, 0), "Ник");
        assert_eq!(word(text, 9), "или");
        assert_eq!(word(text, 24), "почта");
        // Inside a letter floors to the letter's start.
        assert_eq!(word(text, 3), "Ник");
    }

    #[test]
    fn at_the_edge_of_a_word_the_word_wins() {
        let text = "Ник или почта";
        assert_eq!(word_at(text, 6), 0..6);
        assert_eq!(word_at(text, 7), 7..13);
    }

    #[test]
    fn punctuation_splits_an_address() {
        let text = "user@mail.ru";
        assert_eq!(word(text, 2), "user");
        assert_eq!(word(text, 4), "user");
        assert_eq!(word(text, 5), "mail");
        assert_eq!(word(text, 9), "mail");
        assert_eq!(word(text, 11), "ru");
    }

    #[test]
    fn a_run_of_punctuation_or_whitespace_is_a_word_of_its_own() {
        assert_eq!(word("a--b", 2), "--");
        assert_eq!(word("a   b", 2), "   ");
        assert_eq!(word("foo_bar baz", 3), "foo_bar");
        assert_eq!(word("v1.20", 4), "20");
    }

    #[test]
    fn an_empty_text_has_an_empty_word() {
        assert_eq!(word_at("", 0), 0..0);
        assert_eq!(word_at("", 5), 0..0);
    }

    #[test]
    fn ctrl_left_steps_back_by_words() {
        let text = "Ник или почта";
        assert_eq!(prev_word_start(text, 24), 14);
        assert_eq!(prev_word_start(text, 14), 7);
        assert_eq!(prev_word_start(text, 13), 7);
        assert_eq!(prev_word_start(text, 7), 0);
        assert_eq!(prev_word_start(text, 0), 0);
        assert_eq!(prev_word_start("ab  ", 4), 0);
    }

    #[test]
    fn ctrl_right_steps_on_by_words() {
        let text = "Ник или почта";
        assert_eq!(next_word_end(text, 0), 6);
        assert_eq!(next_word_end(text, 6), 13);
        assert_eq!(next_word_end(text, 9), 13);
        assert_eq!(next_word_end(text, 13), 24);
        assert_eq!(next_word_end(text, 24), 24);
        assert_eq!(next_word_end("  ab", 0), 4);
    }

    #[test]
    fn word_motion_stops_at_punctuation() {
        let text = "user@mail.ru";
        assert_eq!(next_word_end(text, 0), 4);
        assert_eq!(next_word_end(text, 4), 5);
        assert_eq!(next_word_end(text, 5), 9);
        assert_eq!(prev_word_start(text, 12), 10);
        assert_eq!(prev_word_start(text, 10), 9);
        assert_eq!(prev_word_start(text, 9), 5);
    }

    #[test]
    fn a_drag_grows_by_whole_units_either_way() {
        let origin = 4..8;
        // Inside the origin: just the origin.
        assert_eq!(grow(&origin, 6, &(4..8)), (4, 8));
        assert_eq!(grow(&origin, 8, &(4..8)), (4, 8));
        // After it: from the origin's start to the end of the unit there.
        assert_eq!(grow(&origin, 10, &(9..12)), (4, 12));
        // Before it: from the origin's end back to the start of the unit.
        assert_eq!(grow(&origin, 1, &(0..3)), (8, 0));
    }
}
