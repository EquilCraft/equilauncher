//! Skin heads: the face cut from the skin, or the first letter of a name.

use std::sync::Arc;

use gpui::{
    App, Hsla, Image, IntoElement, ParentElement, Pixels, RenderOnce, Styled, Window, div, img, px,
};

use crate::theme::{size, theme};

#[derive(Clone)]
pub enum HeadSource {
    /// The face, already cut and scaled (PNG).
    Image(Arc<Image>),
    /// A letter, for an account without a skin.
    Letter(char),
}

impl HeadSource {
    /// The letter head of a name.
    pub fn from_name(name: &str) -> Self {
        HeadSource::Letter(letter_of(name))
    }
}

/// The first character of `name`, uppercased; `?` for an empty name.
pub fn letter_of(name: &str) -> char {
    name.chars().next().map_or('?', upper)
}

/// The uppercase of a letter (its first char, when it expands, as "ß").
fn upper(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

#[derive(IntoElement)]
pub struct Head {
    source: HeadSource,
    size: Pixels,
    ring: Option<Hsla>,
}

/// A square head of `size`. A `ring` is drawn around it and grows the box by
/// the ring's width on every side (`size::HEAD_RING`).
pub fn head(source: HeadSource, size: Pixels, ring: Option<Hsla>) -> Head {
    Head { source, size, ring }
}

impl RenderOnce for Head {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let radius = (self.size / 5.0).max(px(2.0));
        let face = match self.source {
            HeadSource::Image(image) => div()
                .size(self.size)
                .rounded(radius)
                .overflow_hidden()
                .child(img(image).size(self.size))
                .into_any_element(),
            HeadSource::Letter(c) => div()
                .flex()
                .items_center()
                .justify_center()
                .size(self.size)
                .rounded(radius)
                .bg(t.raised)
                .text_color(t.gold_text)
                .text_size(self.size * 0.55)
                .line_height(self.size)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(upper(c).to_string())
                .into_any_element(),
        };
        match self.ring {
            Some(color) => div()
                .flex_none()
                .p(size::HEAD_RING)
                .rounded(radius + size::HEAD_RING)
                .bg(color)
                .child(face),
            None => div().flex_none().child(face),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letter_is_the_uppercased_first_char() {
        assert_eq!(letter_of("steve"), 'S');
        assert_eq!(letter_of("Alex"), 'A');
        assert_eq!(letter_of("ёж"), 'Ё');
        assert_eq!(letter_of("1st"), '1');
    }

    #[test]
    fn an_empty_name_gives_a_question_mark() {
        assert_eq!(letter_of(""), '?');
    }

    #[test]
    fn a_letter_head_comes_from_a_name() {
        assert!(matches!(
            HeadSource::from_name("nova"),
            HeadSource::Letter('N')
        ));
    }
}
