//! The spinner: the loader icon turning. It is the only thing that moves.

use std::time::Duration;

use gpui::{Animation, AnimationExt, Pixels, Styled, Svg, Transformation, percentage};

use crate::icon::{IconName, icon};

/// One full turn.
const TURN: Duration = Duration::from_millis(1000);

/// The loader icon, `size` wide, turning in the current text colour.
pub fn spinner(size: Pixels) -> impl gpui::IntoElement {
    let svg: Svg = icon(IconName::Loader).size(size);
    svg.with_animation("spinner", Animation::new(TURN).repeat(), |svg, delta| {
        svg.with_transformation(Transformation::rotate(percentage(delta)))
    })
}
