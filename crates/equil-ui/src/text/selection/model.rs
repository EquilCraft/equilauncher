//! The range logic of a selection, free of any GPUI state: carets over the
//! numbered text segments of one area, normalising, extraction and
//! select-all.

use std::ops::Range;

/// A caret: a byte offset inside one segment of an area. Carets order by
/// reading order (segment first, then offset).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Caret {
    pub segment: usize,
    pub offset: usize,
}

impl Caret {
    pub fn new(segment: usize, offset: usize) -> Self {
        Self { segment, offset }
    }
}

/// A selection from `anchor` (where the drag began) to `head` (where it is
/// now); `head` may lie before `anchor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Caret,
    pub head: Caret,
}

/// Floors `offset` to a char boundary inside `text`.
pub fn clamp_offset(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl Selection {
    /// A collapsed selection: just the anchor of a drag that has not moved.
    pub fn at(caret: Caret) -> Self {
        Self {
            anchor: caret,
            head: caret,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The two ends in reading order.
    pub fn ordered(&self) -> (Caret, Caret) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// The selected byte range of segment `segment`, `None` when none of its
    /// text is selected.
    pub fn range_in(&self, segment: usize, text: &str) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if segment < start.segment || segment > end.segment {
            return None;
        }
        let lo = if segment == start.segment {
            clamp_offset(text, start.offset)
        } else {
            0
        };
        let hi = if segment == end.segment {
            clamp_offset(text, end.offset)
        } else {
            text.len()
        };
        (lo < hi).then_some(lo..hi)
    }

    /// The selected text of `segments` (index and text, ascending by index),
    /// joined with `\n`, except before a segment `joined` names: it goes on
    /// the line of the previous one. Empty segments inside the selection keep
    /// their line. `None` for a collapsed selection.
    pub fn extract<'a>(
        &self,
        segments: impl IntoIterator<Item = (usize, &'a str)>,
        joined: impl Fn(usize) -> bool,
    ) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let (start, end) = self.ordered();
        let mut out = String::new();
        let mut first = true;
        for (index, text) in segments {
            if index < start.segment || index > end.segment {
                continue;
            }
            if !first && !joined(index) {
                out.push('\n');
            }
            first = false;
            if let Some(range) = self.range_in(index, text) {
                out.push_str(&text[range]);
            }
        }
        Some(out)
    }
}

/// The selection covering all `segments` (index and text, ascending by
/// index); `None` when there are none.
pub fn select_all<'a>(segments: impl IntoIterator<Item = (usize, &'a str)>) -> Option<Selection> {
    let mut first = None;
    let mut last = None;
    for (index, text) in segments {
        first.get_or_insert(index);
        last = Some((index, text.len()));
    }
    let (last, len) = last?;
    Some(Selection {
        anchor: Caret::new(first?, 0),
        head: Caret::new(last, len),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(a: (usize, usize), h: (usize, usize)) -> Selection {
        Selection {
            anchor: Caret::new(a.0, a.1),
            head: Caret::new(h.0, h.1),
        }
    }

    fn segs<'a>(texts: &[&'a str]) -> Vec<(usize, &'a str)> {
        texts.iter().copied().enumerate().collect()
    }

    #[test]
    fn forward_and_backward_inside_one_segment() {
        let texts = segs(&["hello world"]);
        let fwd = sel((0, 2), (0, 7));
        let back = sel((0, 7), (0, 2));
        assert_eq!(fwd.range_in(0, "hello world"), Some(2..7));
        assert_eq!(back.range_in(0, "hello world"), Some(2..7));
        assert_eq!(
            fwd.extract(texts.clone(), |_| false).as_deref(),
            Some("llo w")
        );
        assert_eq!(back.extract(texts, |_| false).as_deref(), Some("llo w"));
    }

    #[test]
    fn collapsed_selection_selects_nothing() {
        let s = Selection::at(Caret::new(0, 3));
        assert!(s.is_empty());
        assert_eq!(s.range_in(0, "hello"), None);
        assert_eq!(s.extract(segs(&["hello"]), |_| false), None);
    }

    #[test]
    fn across_segments_forward_and_backward() {
        let texts = segs(&["first line", "second", "third line"]);
        let fwd = sel((0, 6), (2, 5));
        let back = sel((2, 5), (0, 6));
        for s in [fwd, back] {
            assert_eq!(s.range_in(0, "first line"), Some(6..10));
            assert_eq!(s.range_in(1, "second"), Some(0..6));
            assert_eq!(s.range_in(2, "third line"), Some(0..5));
            assert_eq!(
                s.extract(texts.clone(), |_| false).as_deref(),
                Some("line\nsecond\nthird")
            );
        }
    }

    #[test]
    fn segments_outside_the_selection_are_untouched() {
        let s = sel((1, 0), (1, 3));
        assert_eq!(s.range_in(0, "aaa"), None);
        assert_eq!(s.range_in(2, "ccc"), None);
        assert_eq!(
            s.extract(segs(&["aaa", "bbb", "ccc"]), |_| false)
                .as_deref(),
            Some("bbb")
        );
    }

    #[test]
    fn extraction_works_on_sparse_indices() {
        let s = sel((10, 1), (40, 2));
        let texts = vec![(10, "abc"), (25, "mid"), (40, "xyz")];
        assert_eq!(s.extract(texts, |_| false).as_deref(), Some("bc\nmid\nxy"));
    }

    #[test]
    fn cyrillic_offsets_are_bytes_on_char_boundaries() {
        // Each Cyrillic letter is two bytes.
        let text = "привет мир";
        let s = sel((0, 2), (0, 12));
        assert_eq!(s.range_in(0, text), Some(2..12));
        assert_eq!(
            s.extract(segs(&[text]), |_| false).as_deref(),
            Some("ривет")
        );
        // An offset inside a letter floors to the letter's start.
        let mid = sel((0, 3), (0, 7));
        assert_eq!(mid.range_in(0, text), Some(2..6));
        assert_eq!(clamp_offset("ж", 1), 0);
        assert_eq!(clamp_offset("ж", 2), 2);
        assert_eq!(clamp_offset("ж", 99), 2);
    }

    #[test]
    fn empty_segments_keep_their_line() {
        let texts = segs(&["one", "", "three"]);
        let s = sel((0, 1), (2, 2));
        assert_eq!(s.range_in(1, ""), None);
        assert_eq!(s.extract(texts, |_| false).as_deref(), Some("ne\n\nth"));
        let only_empty = sel((0, 0), (1, 0));
        assert!(!only_empty.is_empty());
        assert_eq!(
            only_empty.extract(segs(&["", ""]), |_| false).as_deref(),
            Some("\n")
        );
    }

    #[test]
    fn a_joined_segment_continues_the_previous_line() {
        let texts = segs(&["Discord: ", "наш сервер", "next line"]);
        let all = select_all(texts.clone()).expect("selection");
        let joined = |i: usize| i == 1;
        assert_eq!(
            all.extract(texts.clone(), joined).as_deref(),
            Some("Discord: наш сервер\nnext line")
        );
        // A joined segment that starts the selection adds nothing before it.
        let from_second = sel((1, 0), (2, 4));
        assert_eq!(
            from_second.extract(texts, joined).as_deref(),
            Some("наш сервер\nnext")
        );
    }

    #[test]
    fn select_all_covers_first_to_last() {
        let texts = segs(&["ab", "", "cde"]);
        let all = select_all(texts.clone()).expect("selection");
        assert_eq!(all, sel((0, 0), (2, 3)));
        assert_eq!(all.extract(texts, |_| false).as_deref(), Some("ab\n\ncde"));
    }

    #[test]
    fn select_all_without_segments_is_none() {
        assert_eq!(select_all(Vec::new()), None);
    }

    #[test]
    fn select_all_of_one_segment_and_of_sparse_segments() {
        assert_eq!(select_all([(0, "héllo")]), Some(sel((0, 0), (0, 6))));
        let sparse = select_all([(4, "a"), (9, "bcd")]).expect("selection");
        assert_eq!(sparse, sel((4, 0), (9, 3)));
    }

    #[test]
    fn select_all_of_one_empty_segment_is_collapsed() {
        let all = select_all([(0, "")]).expect("selection");
        assert!(all.is_empty());
    }
}
