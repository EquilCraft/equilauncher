//! The spinner: the loader icon turning. It is the only thing that moves.

use std::time::Duration;

use gpui::{Animation, AnimationExt, Hsla, Pixels, Styled, Svg, Transformation, percentage};

use crate::icon::{IconName, icon};

/// One full turn.
const TURN: Duration = Duration::from_millis(1000);

/// The loader icon, `size` wide, turning in `color`.
pub fn spinner(size: Pixels, color: Hsla) -> impl gpui::IntoElement {
    let svg: Svg = icon(IconName::Loader, color).size(size);
    svg.with_animation("spinner", Animation::new(TURN).repeat(), |svg, delta| {
        svg.with_transformation(Transformation::rotate(percentage(delta)))
    })
}
