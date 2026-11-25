//! The splash (B1) and the start error card (G1-G3, J3).

use std::rc::Rc;

use equil_format::contacts::Contacts;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Entity, IntoElement, ParentElement,
    SharedString, Styled, Transformation, Window, div, percentage, px,
};

use crate::app::{CopySource, LauncherModel, StartErrorKind, brand_name};
use crate::components::contacts::text_count;
use crate::components::{
    Button, ButtonKind, SharedHandler, brand_mark, card, contacts, demo_badge, details,
};
use crate::i18n::t;
use crate::icon::{IconName, icon};
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{TypeStyle, size, theme};

/// The mark's height on the splash.
const SPLASH_MARK_H: f32 = 116.0;
/// One turn of the splash spinner.
const SPIN: Duration = Duration::from_millis(1000);
/// The title takes index 0 of the card's selection area and the body 1; the
/// contacts and the details follow.
const FIRST_CONTACT_INDEX: usize = 2;

/// What the primary row of the card does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAction {
    /// Starts over.
    Retry,
    /// Quits: there is nothing to retry.
    Close,
}

/// The body text of a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// One of the launcher's own strings.
    Id(&'static str),
    /// The backend's words, shown as they came.
    Verbatim(String),
}

/// Everything an error card shows.
pub struct ErrorCard {
    pub icon: IconName,
    pub title: SharedString,
    pub body: Body,
    pub contacts: Contacts,
    pub details: Option<SharedString>,
    pub action: CardAction,
}

/// The icon, title id and body of the cards that are not the demo's own.
pub fn parts(kind: &StartErrorKind) -> (IconName, &'static str, Body) {
    match kind {
        StartErrorKind::NoConnection => (
            IconName::WifiOff,
            "start-no-connection-title",
            Body::Id("start-no-connection-body"),
        ),
        StartErrorKind::Refused(message) => (
            IconName::AlertCircle,
            "start-refused-title",
            Body::Verbatim(message.clone()),
        ),
        StartErrorKind::Server => (
            IconName::AlertCircle,
            "start-server-title",
            Body::Id("start-server-body"),
        ),
        StartErrorKind::KeyChanged => (
            IconName::Key,
            "demo-key-changed-title",
            Body::Id("demo-key-changed-body"),
        ),
    }
}

/// The place of the details text in the card's selection area.
pub fn details_index(contacts: &Contacts) -> usize {
    if contacts.is_empty() {
        FIRST_CONTACT_INDEX
    } else {
        FIRST_CONTACT_INDEX + text_count(contacts)
    }
}

/// The loader icon turning in `color`. An icon takes its colour from its own
/// style, not from its parent's text colour.
fn gold_spinner(color: gpui::Hsla) -> impl IntoElement {
    icon(IconName::Loader).text_color(color).with_animation(
        "splash-spinner",
        Animation::new(SPIN).repeat(),
        |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
    )
}

/// The splash: the mark, the name and the spinner with its line.
pub fn splash(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let colors = *theme(cx);
    let (name, branding, badge) = {
        let model = model.read(cx);
        (
            brand_name(model),
            model.config.branding.clone(),
            demo_badge(&model.config.branding, cx),
        )
    };
    let status = div()
        .mt(px(20.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_body()
        .text_color(colors.muted)
        .child(gold_spinner(colors.gold))
        .child(selectable(area, 1, t(cx, "start-loading")));
    div()
        .flex()
        .flex_col()
        .items_center()
        .child(brand_mark(&branding, px(SPLASH_MARK_H), window))
        .child(
            div()
                .mt(px(16.0))
                .text_title()
                .text_color(colors.ivory)
                .child(selectable(area, 0, name)),
        )
        .children(badge.map(|badge| div().mt(px(16.0)).child(badge)))
        .child(status)
        .into_any_element()
}

/// The card of a start error: the icon only in the title row, the contacts,
/// the details and the one button.
pub fn error_card(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    details_open: bool,
    card_data: ErrorCard,
    cx: &mut App,
) -> AnyElement {
    let colors = *theme(cx);
    let ErrorCard {
        icon: icon_name,
        title,
        body,
        contacts: contact_lines,
        details: details_text,
        action,
    } = card_data;

    let (body_text, body_color) = match body {
        Body::Id(id) => (t(cx, id), colors.muted),
        Body::Verbatim(message) => (SharedString::from(message), colors.text),
    };
    let head = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_heading()
                .text_color(colors.text)
                .child(icon(icon_name).size(size::ICON_LG).text_color(colors.red))
                .child(selectable(area, 0, title)),
        )
        .child(
            div()
                .text_body()
                .text_color(body_color)
                .child(selectable(area, 1, body_text)),
        );

    let contact_block = (!contact_lines.is_empty()).then(|| {
        div()
            .text_color(colors.text)
            .child(contacts(&contact_lines, area, FIRST_CONTACT_INDEX))
    });
    let details_block = details_text.map(|text| {
        let on_toggle: SharedHandler = Rc::new({
            let model = model.clone();
            move |_, cx| model.update(cx, |model, cx| model.toggle_start_details(cx))
        });
        let on_copy: SharedHandler = Rc::new({
            let model = model.clone();
            move |_, cx| model.update(cx, |model, cx| model.copy_source(&CopySource::RunLog, cx))
        });
        details(
            "start-details",
            text,
            details_open,
            on_toggle,
            on_copy,
            area,
            details_index(&contact_lines),
        )
    });
    let button = match action {
        CardAction::Retry => {
            let model = model.clone();
            Button::new("start-retry", t(cx, "start-retry"), ButtonKind::Primary)
                .icon(IconName::RefreshCw)
                .full_width()
                .on_click(move |_, _, cx| model.update(cx, |model, cx| model.start(cx)))
        }
        CardAction::Close => Button::new("demo-close", t(cx, "demo-close"), ButtonKind::Ghost)
            .full_width()
            .on_click(|_, _, cx| cx.quit()),
    };

    card(
        div()
            .w(size::LOGIN_CARD_W - px(2.0))
            .p(size::LOGIN_CARD_PAD)
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(head)
            .children(contact_block)
            .children(details_block)
            .child(button),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_has_its_own_icon_and_title() {
        let (icon, title, body) = parts(&StartErrorKind::NoConnection);
        assert_eq!(icon, IconName::WifiOff);
        assert_eq!(title, "start-no-connection-title");
        assert_eq!(body, Body::Id("start-no-connection-body"));
        let (_, title, body) = parts(&StartErrorKind::Server);
        assert_eq!(title, "start-server-title");
        assert_eq!(body, Body::Id("start-server-body"));
        let (icon, title, _) = parts(&StartErrorKind::KeyChanged);
        assert_eq!((icon, title), (IconName::Key, "demo-key-changed-title"));
    }

    #[test]
    fn a_refusal_keeps_the_backend_words() {
        let (_, title, body) = parts(&StartErrorKind::Refused("Вы заблокированы".to_owned()));
        assert_eq!(title, "start-refused-title");
        assert_eq!(body, Body::Verbatim("Вы заблокированы".to_owned()));
    }

    #[test]
    fn the_details_follow_the_contacts_in_the_area() {
        assert_eq!(details_index(&Contacts::default()), 2);
        let lines = Contacts(vec![
            "Discord: [our server](https://d.example/x)".to_owned(),
        ]);
        assert_eq!(details_index(&lines), 2 + text_count(&lines));
    }
}
