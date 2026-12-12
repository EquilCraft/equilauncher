//! Helpers of the gpui tests of the texts: clicks as the platform counts
//! them.

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, VisualTestContext,
};

/// A left press and release at `position`, the `count`-th click in a row.
pub(crate) fn click(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    count: usize,
    modifiers: Modifiers,
) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
    });
}

/// `count` left clicks in a row at `position`: a double click is 2.
pub(crate) fn clicks(cx: &mut VisualTestContext, position: Point<Pixels>, count: usize) {
    for n in 1..=count {
        click(cx, position, n, Modifiers::none());
    }
}

/// `count` lines `0123456789…` of `len` chars each.
pub(crate) fn digits(count: usize, len: usize) -> Vec<String> {
    let line: String = "0123456789".chars().cycle().take(len).collect();
    vec![line; count]
}

/// A view like the log: one selectable line per row of a list that scrolls
/// both ways, in a fixed box with the log's padding and the scrollbars in it.
pub(crate) struct ScrolledLines {
    pub area: gpui::Entity<crate::text::selection::SelectionArea>,
    pub scroll: gpui::UniformListScrollHandle,
    pub bars: crate::components::Scrollbars,
    lines: std::rc::Rc<Vec<gpui::SharedString>>,
}

/// The box of [`ScrolledLines`] and its padding: the view is 456 × 300.
pub(crate) const BOX_W: f32 = 500.0;
pub(crate) const BOX_H: f32 = 320.0;
pub(crate) const PAD_LEFT: f32 = 16.0;
pub(crate) const PAD_RIGHT: f32 = 28.0;
pub(crate) const PAD_Y: f32 = 10.0;

impl ScrolledLines {
    /// A window with these lines; the area's viewport is the list.
    pub(crate) fn open(
        cx: &mut gpui::TestAppContext,
        lines: Vec<String>,
    ) -> (gpui::Entity<Self>, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default());
            crate::text::selection::bind_keys(cx);
        });
        let area = cx.update(crate::text::selection::SelectionArea::new);
        let scroll = gpui::UniformListScrollHandle::new();
        let viewport = scroll.0.borrow().base_handle.clone();
        area.update(cx, |area, _| area.set_viewport(Some(viewport)));
        let lines = std::rc::Rc::new(lines.into_iter().map(Into::into).collect());
        cx.add_window_view(move |_, _| Self {
            area,
            scroll,
            bars: crate::components::Scrollbars::default(),
            lines,
        })
    }

    /// Shows these lines instead, as a log that grew.
    pub(crate) fn set_lines(&mut self, lines: Vec<String>) {
        self.lines = std::rc::Rc::new(lines.into_iter().map(Into::into).collect());
    }

    pub(crate) fn offset(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.offset()
    }

    pub(crate) fn max_offset(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.max_offset()
    }

    pub(crate) fn view_bounds(&self) -> gpui::Bounds<Pixels> {
        self.scroll.0.borrow().base_handle.bounds()
    }
}

impl gpui::Render for ScrolledLines {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _, px};
        let keep = self.area.read(cx).is_dragging();
        let bars = crate::components::scrollbars(
            &self.scroll.0.borrow().base_handle,
            &self.bars,
            keep,
            crate::theme::theme(cx),
        );
        let (area, lines) = (self.area.clone(), self.lines.clone());
        let widest = lines
            .iter()
            .enumerate()
            .rev()
            .max_by_key(|(_, line)| line.len())
            .map_or(0, |(index, _)| index);
        let list = gpui::uniform_list("lines", lines.len(), move |range, _, _| {
            range
                .map(|index| {
                    gpui::div()
                        .h(px(18.0))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(crate::text::selection::selectable(
                            &area,
                            index,
                            lines[index].clone(),
                        ))
                })
                .collect::<Vec<_>>()
        })
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(widest))
        .track_scroll(&self.scroll)
        .flex_1();
        gpui::div()
            .flex()
            .flex_col()
            .w(px(BOX_W))
            .h(px(BOX_H))
            .pl(px(PAD_LEFT))
            .pr(px(PAD_RIGHT))
            .py(px(PAD_Y))
            .child(bars)
            .child(list)
    }
}
