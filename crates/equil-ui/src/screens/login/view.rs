//! Drawing the login steps: the card of the login window and the modal of
//! the account switcher share one body.

use std::cell::Cell;

use equil_api::wire::{Step, StepKind};
use gpui::{
    AnyElement, App, BoxShadow, Entity, Focusable as _, FontWeight, IntoElement, ParentElement,
    SharedString, Styled, Window, black, div, point, px,
};

use super::Host;
use super::rules::{
    card_can_cancel, card_locks, completes_elsewhere, shows_start_over, shows_waiting,
};
use crate::app::{LauncherModel, LoginReason, Overlay, Route};
use crate::components::{Button, ButtonKind, NoteKind, card, note, spinner};
use crate::i18n::{t, t_args};
use crate::icon::IconName;
use crate::text::input::TextInput;
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{TypeStyle, size, theme};

/// The width of the add-account modal (C4).
const MODAL_W: gpui::Pixels = px(380.0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// The card of the login window: full-width buttons.
    Card,
    /// The modal: the title row carries the ✕, the buttons sit on the right.
    Modal,
}

/// Hands out the reading-order indices of one area.
#[derive(Default)]
struct Order(Cell<usize>);

impl Order {
    fn next(&self) -> usize {
        let index = self.0.get();
        self.0.set(index + 1);
        index
    }
}

/// What a frame needs of the state, copied out of the model.
struct Snapshot {
    step: Option<Step>,
    fields: Vec<(SharedString, Entity<TextInput>)>,
    busy: bool,
    /// The flow cannot go on: Continue is disabled.
    ended: bool,
    message: Option<SharedString>,
    start_over: bool,
    /// The card can go back to the main screen: an account is in use.
    can_cancel: bool,
    /// B7: shown above the first step.
    session_note: Option<SharedString>,
    area: Entity<SelectionArea>,
}

/// The login card on [`Route::Login`].
pub fn render(model: &Entity<LauncherModel>, window: &mut Window, cx: &mut App) -> AnyElement {
    let Route::Login(reason) = model.read(cx).route else {
        return div().into_any_element();
    };
    let Some(snapshot) = snapshot(model, Host::Route(reason), window, cx) else {
        return div().into_any_element();
    };
    let body = body(model, snapshot, Layout::Card, cx);
    let content = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .p(size::LOGIN_CARD_PAD)
        .child(body);
    div()
        .flex()
        .flex_col()
        .w(size::LOGIN_CARD_W)
        .child(card(content))
        .into_any_element()
}

/// The login steps in the modal of [`Overlay::AddAccount`].
pub fn render_add_account(
    model: &Entity<LauncherModel>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if model.read(cx).overlay != Some(Overlay::AddAccount) {
        return div().into_any_element();
    }
    let Some(snapshot) = snapshot(model, Host::Modal, window, cx) else {
        return div().into_any_element();
    };
    let body = body(model, snapshot, Layout::Modal, cx);
    let th = *theme(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .w(MODAL_W)
        .p(size::DIALOG_PAD)
        .rounded(size::RADIUS_XL)
        .border_1()
        .border_color(th.line_strong)
        .bg(th.surface_2)
        .text_color(th.text)
        .shadow(vec![BoxShadow {
            color: black().alpha(0.6),
            offset: point(px(0.0), px(12.0)),
            blur_radius: px(32.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(body)
        .into_any_element()
}

/// Starts the flow of `host` when it is not running yet, and copies out what a
/// frame draws. The first input is focused here, where the window is known.
fn snapshot(
    model: &Entity<LauncherModel>,
    host: Host,
    window: &mut Window,
    cx: &mut App,
) -> Option<Snapshot> {
    if model.read(cx).login.host != Some(host) {
        model.update(cx, |model, cx| model.login_begin(host, cx));
    }
    let focus = model.update(cx, |model, _| model.login.focus.take());
    let fields: Vec<_> = model
        .read(cx)
        .login
        .inputs
        .iter()
        .map(|field| (field.label.clone(), field.input.clone()))
        .collect();
    if model.read(cx).login.ended {
        // An ended flow takes no more answers: a field must not keep the
        // keyboard.
        let focused = fields
            .iter()
            .any(|(_, input)| input.read(cx).focus_handle(cx).is_focused(window));
        if focused {
            window.blur(cx);
        }
    } else if let Some((_, input)) = focus.and_then(|index| fields.get(index)) {
        let handle = input.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }
    let model_ref = model.read(cx);
    let state = &model_ref.login;
    let session_note = match host {
        Host::Route(LoginReason::SessionEnded(uuid)) if state.step_number <= 1 => model_ref
            .accounts
            .iter()
            .find(|row| row.info.uuid == uuid)
            .map(|row| row.info.username.clone()),
        _ => None,
    }
    .map(|name| t_args(cx, "common-session-ended", &[("name", name.into())]));
    Some(Snapshot {
        step: state.step.clone(),
        fields,
        busy: state.busy,
        ended: state.ended,
        message: state.message.clone(),
        start_over: shows_start_over(state.step_number, state.ended, state.message.is_some()),
        can_cancel: card_can_cancel(model_ref.current.is_some()),
        session_note,
        area: state.area.clone()?,
    })
}

/// The steps: note, title row, fields, messages and buttons.
fn body(model: &Entity<LauncherModel>, snap: Snapshot, layout: Layout, cx: &mut App) -> AnyElement {
    let th = *theme(cx);
    let order = Order::default();
    let area = &snap.area;

    let Some(step) = snap.step.as_ref() else {
        // The first answer is on its way.
        let loading = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_body()
            .text_color(th.muted)
            .child(spinner(size::ICON, th.gold))
            .child(selectable(area, order.next(), t(cx, "login-connecting")));
        return div().child(loading).into_any_element();
    };

    let session_note = snap.session_note.clone().map(|text| {
        note(
            NoteKind::Info,
            IconName::Info,
            selectable(area, order.next(), text),
        )
    });
    let title = step.title.clone().map(SharedString::from);
    let message = step.message.clone().map(SharedString::from);
    let header = match layout {
        Layout::Card => div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(title.map(|text| {
                div()
                    .text_heading()
                    .child(selectable(area, order.next(), text))
            }))
            .children(message.map(|text| {
                div()
                    .text_body()
                    .text_color(th.muted)
                    .child(selectable(area, order.next(), text))
            })),
        Layout::Modal => {
            let close = {
                let model = model.clone();
                Button::new("login-close", "", ButtonKind::Text)
                    .icon(IconName::X)
                    .small()
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| model.set_overlay(None, cx));
                    })
            };
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_dialog_title()
                                .children(title.map(|text| selectable(area, order.next(), text))),
                        )
                        .child(close),
                )
                .children(message.map(|text| {
                    div().text_body().text_color(th.muted).child(selectable(
                        area,
                        order.next(),
                        text,
                    ))
                }))
        }
    };

    let fields = snap.fields.iter().map(|(label, input)| {
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_secondary()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(th.text)
                    .child(selectable(area, order.next(), label.clone())),
            )
            .child(input.clone())
    });

    // A form completed elsewhere waits as an external step does, without
    // the browser.
    let elsewhere = completes_elsewhere(step);
    let waits = step.kind == StepKind::External || elsewhere;
    let external = (step.kind == StepKind::External).then(|| {
        note(
            NoteKind::Info,
            IconName::ExternalLink,
            selectable(area, order.next(), t(cx, "login-external-opened")),
        )
    });
    let waiting = (waits && shows_waiting(snap.ended)).then(|| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_body()
            .text_color(th.muted)
            .child(spinner(size::ICON, th.gold))
            .child(selectable(area, order.next(), t(cx, "login-waiting")))
    });

    let refusal = snap.message.clone().map(|text| {
        note(
            NoteKind::Error,
            IconName::AlertCircle,
            selectable(area, order.next(), text),
        )
    });

    // A form completed elsewhere has nothing to send.
    let main_button = match step.kind {
        StepKind::Form if elsewhere => None,
        StepKind::Form => {
            let model = model.clone();
            Some(
                Button::new(
                    "login-continue",
                    t(cx, "login-continue"),
                    ButtonKind::Primary,
                )
                .loading(snap.busy)
                .disabled(card_locks(snap.busy, snap.ended).main_disabled)
                .on_click(move |_, _, cx| {
                    model.update(cx, |model, cx| model.login_submit(cx));
                }),
            )
        }
        StepKind::External => {
            let model = model.clone();
            Some(
                Button::new(
                    "login-reopen",
                    t(cx, "login-external-reopen"),
                    ButtonKind::Secondary,
                )
                .icon(IconName::ExternalLink)
                .disabled(card_locks(snap.busy, snap.ended).main_disabled)
                .on_click(move |_, _, cx| model.update(cx, |model, _| model.login_reopen())),
            )
        }
    };
    let buttons = match layout {
        Layout::Card => {
            let back = snap.can_cancel.then(|| {
                let model = model.clone();
                Button::new("login-back", t(cx, "login-back"), ButtonKind::Ghost)
                    .full_width()
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| model.set_route(Route::Main, cx));
                    })
            });
            // With nothing to send and no account to go back to, only
            // "Начать заново" is left below.
            (main_button.is_some() || back.is_some()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(main_button.map(Button::full_width))
                    .children(back)
            })
        }
        Layout::Modal => {
            let cancel = {
                let model = model.clone();
                Button::new("login-cancel", t(cx, "login-cancel"), ButtonKind::Ghost).on_click(
                    move |_, _, cx| {
                        model.update(cx, |model, cx| model.set_overlay(None, cx));
                    },
                )
            };
            Some(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(cancel)
                    .children(main_button),
            )
        }
    };
    let start_over = snap.start_over.then(|| {
        let model = model.clone();
        div().flex().justify_center().child(
            Button::new(
                "login-start-over",
                t(cx, "login-start-over"),
                ButtonKind::Text,
            )
            .icon(IconName::ArrowLeft)
            .small()
            .on_click(move |_, _, cx| {
                model.update(cx, |model, cx| model.login_restart(cx));
            }),
        )
    });

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .children(session_note)
        .child(header)
        .children(fields)
        .children(external)
        .children(waiting)
        .children(refusal)
        .children(buttons)
        .children(start_over)
        .into_any_element()
}
