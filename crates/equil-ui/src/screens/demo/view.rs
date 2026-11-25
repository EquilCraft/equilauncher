//! The backend-URL card (J1).

use gpui::{
    AnyElement, App, Entity, FontWeight, IntoElement, ParentElement, Styled, Window, div, px, rgb,
};

use crate::app::LauncherModel;
use crate::components::{Button, ButtonKind, NoteKind, card, note};
use crate::i18n::t;
use crate::icon::IconName;
use crate::text::input::TextInput;
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{TypeStyle, size, theme};

/// The colour of a field's label (the mockups' `#cfcac2`).
const LABEL: u32 = 0x00cf_cac2;

/// The card: title and hint, the URL field, the note about the pinned key, the
/// error line and "Подключиться".
pub(super) fn form(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    input: &Entity<TextInput>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let colors = *theme(cx);
    let (busy, error, focus) = {
        let state = &model.read(cx).demo;
        (state.busy, state.error.clone(), state.focus_pending)
    };
    if focus {
        input.update(cx, |input, cx| input.focus(window, cx));
        model.update(cx, |model, _| model.demo.focus_pending = false);
    }

    let head = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_heading()
                .text_color(colors.text)
                .child(selectable(area, 0, t(cx, "demo-url-title"))),
        )
        .child(div().text_body().text_color(colors.muted).child(selectable(
            area,
            1,
            t(cx, "demo-url-hint"),
        )));
    let field = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_secondary()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(LABEL))
                .child(selectable(area, 2, t(cx, "demo-url-label"))),
        )
        .child(input.clone());
    let pin_note = note(
        NoteKind::Info,
        IconName::Key,
        selectable(area, 3, t(cx, "demo-pin-note")),
    );
    let error_note = error.map(|text| {
        note(
            NoteKind::Error,
            IconName::AlertCircle,
            selectable(area, 4, text),
        )
    });
    let connect = {
        let model = model.clone();
        Button::new("demo-connect", t(cx, "demo-connect"), ButtonKind::Primary)
            .full_width()
            .loading(busy)
            .on_click(move |_, _, cx| model.update(cx, |model, cx| model.demo_connect(cx)))
    };

    card(
        div()
            .w(size::LOGIN_CARD_W - px(2.0))
            .p(size::LOGIN_CARD_PAD)
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(head)
            .child(field)
            .child(pin_note)
            .children(error_note)
            .child(connect),
    )
    .into_any_element()
}
