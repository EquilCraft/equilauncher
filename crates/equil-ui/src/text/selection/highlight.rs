//! Merging the caller's colour runs with the selection background into the
//! sorted, non-overlapping highlights `StyledText` takes.

use std::ops::Range;

use gpui::{HighlightStyle, Hsla};

use super::model::clamp_offset;

/// Colour runs and the selected range of `text`, as highlights in order.
/// Later colour runs win where they overlap. Bytes with neither a colour nor
/// the selection get no highlight.
pub fn merge(
    text: &str,
    colors: &[(Range<usize>, Hsla)],
    selected: Option<Range<usize>>,
    selection_bg: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let fit = |range: &Range<usize>| clamp_offset(text, range.start)..clamp_offset(text, range.end);
    let colors: Vec<(Range<usize>, Hsla)> = colors.iter().map(|(r, c)| (fit(r), *c)).collect();
    let selected = selected.map(|r| fit(&r));

    let mut cuts: Vec<usize> = colors
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .chain(selected.iter().flat_map(|r| [r.start, r.end]))
        .collect();
    cuts.sort_unstable();
    cuts.dedup();

    let mut out = Vec::new();
    for pair in cuts.windows(2) {
        let piece = pair[0]..pair[1];
        let color = colors
            .iter()
            .rev()
            .find(|(r, _)| r.start <= piece.start && piece.end <= r.end)
            .map(|(_, c)| *c);
        let background_color = selected
            .as_ref()
            .filter(|r| r.start <= piece.start && piece.end <= r.end)
            .map(|_| selection_bg);
        if color.is_some() || background_color.is_some() {
            out.push((
                piece,
                HighlightStyle {
                    color,
                    background_color,
                    ..HighlightStyle::default()
                },
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::rgb;

    fn red() -> Hsla {
        rgb(0xff0000).into()
    }
    fn blue() -> Hsla {
        rgb(0x0000ff).into()
    }
    fn gold() -> Hsla {
        rgb(0xf0bb3b).into()
    }

    #[test]
    fn nothing_to_paint() {
        assert!(merge("hello", &[], None, gold()).is_empty());
    }

    #[test]
    fn selection_alone() {
        let out = merge("hello", &[], Some(1..4), gold());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 1..4);
        assert_eq!(out[0].1.background_color, Some(gold()));
        assert_eq!(out[0].1.color, None);
    }

    #[test]
    fn colors_alone() {
        let out = merge("hello", &[(0..2, red())], None, gold());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 0..2);
        assert_eq!(out[0].1.color, Some(red()));
        assert_eq!(out[0].1.background_color, None);
    }

    #[test]
    fn selection_splits_a_colour_run_and_keeps_its_colour() {
        let out = merge("hello world", &[(0..8, red())], Some(4..11), gold());
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, vec![0..4, 4..8, 8..11]);
        assert_eq!(out[0].1.background_color, None);
        assert_eq!(out[1].1.color, Some(red()));
        assert_eq!(out[1].1.background_color, Some(gold()));
        assert_eq!(out[2].1.color, None);
        assert_eq!(out[2].1.background_color, Some(gold()));
    }

    #[test]
    fn later_colour_wins_and_output_is_sorted() {
        let out = merge("abcdef", &[(0..4, red()), (2..6, blue())], None, gold());
        let ranges: Vec<_> = out.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, vec![0..2, 2..4, 4..6]);
        assert_eq!(out[0].1.color, Some(red()));
        assert_eq!(out[1].1.color, Some(blue()));
        assert_eq!(out[2].1.color, Some(blue()));
    }

    #[test]
    fn cuts_floor_to_char_boundaries() {
        let out = merge("жж", &[], Some(1..3), gold());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 0..2);
    }

    #[test]
    fn ranges_past_the_end_are_clamped() {
        let out = merge("abc", &[(1..99, red())], None, gold());
        assert_eq!(out[0].0, 1..3);
    }
}
