//! "Details" with "Copy": a toggle for the technical text of an error, and a
//! button that copies the whole text, open or not.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Task, Window, div, px, rgb,
};

use crate::components::button::{Button, ButtonKind};
use crate::i18n::t;
use crate::icon::IconName;
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{MONO_FONT, size, theme};

/// A handler of a click that needs no event.
pub type SharedHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// How long "Copy" reads "Copied".
const COPIED_FOR: Duration = Duration::from_secs(2);

/// The colour of the technical text (the mockups' `#b9b3a8`).
const DETAILS_TEXT: u32 = 0x00b9_b3a8;

/// The icon in front of "Details".
pub fn chevron(open: bool) -> IconName {
    if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}

/// The icon and string id of the copy button.
pub fn copy_label(copied: bool) -> (IconName, &'static str) {
    if copied {
        (IconName::Check, "common-copied")
    } else {
        (IconName::Copy, "common-copy")
    }
}

/// "Details" with a chevron and "Copy"; when `open`, the selectable `text`
/// in mono 11.5/16 under them. `on_copy` puts the whole text on the
/// clipboard (the caller knows what "whole" is); the button then reads
/// "Copied" for 2 s. `index` is the place of `text` in `area`.
pub fn details(
    id: impl Into<ElementId>,
    text: SharedString,
    open: bool,
    on_toggle: SharedHandler,
    on_copy: SharedHandler,
    area: &Entity<SelectionArea>,
    index: usize,
) -> AnyElement {
    Details {
        id: id.into(),
        text,
        open,
        on_toggle,
        on_copy,
        area: area.clone(),
        index,
    }
    .into_any_element()
}

/// The "Copied" flag of one details block; it outlives the frames.
#[derive(Default)]
struct CopyState {
    copied: bool,
    /// Dropping it cancels the pending reset, so a second click restarts the 2 s.
    reset: Option<Task<()>>,
}

impl CopyState {
    fn mark(&mut self, cx: &mut Context<Self>) {
        self.copied = true;
        self.reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |state, cx| {
                state.copied = false;
                state.reset = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

#[derive(IntoElement)]
struct Details {
    id: ElementId,
    text: SharedString,
    open: bool,
    on_toggle: SharedHandler,
    on_copy: SharedHandler,
    area: Entity<SelectionArea>,
    index: usize,
}

impl RenderOnce for Details {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state: Entity<CopyState> =
            window.use_keyed_state((self.id.clone(), "copy"), cx, |_, _| CopyState::default());
        let (copy_icon, copy_id) = copy_label(state.read(cx).copied);

        let on_toggle = self.on_toggle;
        let toggle = Button::new(
            (self.id.clone(), "toggle"),
            t(cx, "common-details"),
            ButtonKind::Text,
        )
        .icon(chevron(self.open))
        .small()
        .on_click(move |_, window, cx| on_toggle(window, cx));

        let on_copy = self.on_copy;
        let copy = Button::new((self.id.clone(), "copy"), t(cx, copy_id), ButtonKind::Text)
            .icon(copy_icon)
            .small()
            .on_click(move |_, window, cx| {
                on_copy(window, cx);
                state.update(cx, |state, cx| state.mark(cx));
            });

        let t = theme(cx);
        let body = self.open.then(|| {
            div()
                .mt(px(6.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(size::RADIUS_SM)
                .border_1()
                .border_color(t.line)
                .bg(t.side)
                .text_color(rgb(DETAILS_TEXT))
                .font_family(MONO_FONT)
                .text_size(px(11.5))
                .line_height(px(16.0))
                .child(selectable(&self.area, self.index, self.text))
        });
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    // The buttons' own padding lines the first label up with the text.
                    .ml(px(-10.0))
                    .child(toggle)
                    .child(copy),
            )
            .children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chevron_follows_the_state() {
        assert_eq!(chevron(false), IconName::ChevronRight);
        assert_eq!(chevron(true), IconName::ChevronDown);
    }

    #[test]
    fn the_copy_button_reads_copied_after_a_copy() {
        assert_eq!(copy_label(false), (IconName::Copy, "common-copy"));
        assert_eq!(copy_label(true), (IconName::Check, "common-copied"));
    }
}
