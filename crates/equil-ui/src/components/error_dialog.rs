//! A dialog built from data: the messages of G1–G13 (an error, a notice that
//! needs an answer) share one layout of text, contacts, details and buttons.

use std::rc::Rc;

use equil_format::contacts::Contacts;
use gpui::{
    AnyElement, App, ElementId, Entity, FontWeight, IntoElement, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window, div, px,
};

use crate::components::button::{Button, ButtonKind};
use crate::components::contacts::{contacts, text_count};
use crate::components::details::{SharedHandler, details};
use crate::components::dialog::dialog;
use crate::components::note::NoteKind;
use crate::icon::IconName;
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::theme;

/// What an error dialog shows.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogContent {
    pub icon: Option<(IconName, NoteKind)>,
    pub title: SharedString,
    /// One paragraph per item.
    pub body: Vec<SharedString>,
    /// (label, value) rows under the body, in two columns.
    pub pairs: Vec<(SharedString, SharedString)>,
    /// The admin's contacts, from the manifest.
    pub contacts: Option<Contacts>,
    /// The technical text under "Details".
    pub details: Option<SharedString>,
    /// The buttons in order; the primary or danger one goes last, so it ends
    /// up rightmost.
    pub buttons: Vec<(SharedString, ButtonKind)>,
}

/// The index of the first contact text in the selection area: after the body
/// paragraphs and the two texts of every pair.
fn contacts_index(content: &DialogContent) -> usize {
    content.body.len() + content.pairs.len() * 2
}

/// The index of the details text in the selection area: after the body
/// paragraphs, the pairs and the contacts.
pub fn details_index(content: &DialogContent) -> usize {
    contacts_index(content) + shown_contacts(content).map_or(0, text_count)
}

/// The contacts, unless the admin listed none.
fn shown_contacts(content: &DialogContent) -> Option<&Contacts> {
    content.contacts.as_ref().filter(|c| !c.is_empty())
}

/// The label column of the pairs, wide enough for "From" and "To".
const PAIR_LABEL_W: Pixels = px(32.0);

/// Called with the index of the clicked button.
pub type ButtonHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A dialog of `content`. Its texts take the indices of `area` in reading
/// order: the paragraphs, the pairs (label, then value), the contacts, then
/// the details.
pub fn error_dialog(
    id: impl Into<ElementId>,
    content: &DialogContent,
    area: &Entity<SelectionArea>,
    details_open: bool,
    on_toggle: SharedHandler,
    on_copy: SharedHandler,
    on_button: ButtonHandler,
) -> AnyElement {
    ErrorDialog {
        id: id.into(),
        content: content.clone(),
        area: area.clone(),
        details_open,
        on_toggle,
        on_copy,
        on_button,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct ErrorDialog {
    id: ElementId,
    content: DialogContent,
    area: Entity<SelectionArea>,
    details_open: bool,
    on_toggle: SharedHandler,
    on_copy: SharedHandler,
    on_button: ButtonHandler,
}

impl RenderOnce for ErrorDialog {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = theme(cx);
        let (muted, text) = (colors.muted, colors.text);
        let details_at = details_index(&self.content);
        let contacts_at = contacts_index(&self.content);
        let body_len = self.content.body.len();
        let shown = shown_contacts(&self.content).cloned();
        let DialogContent {
            icon,
            title,
            body,
            pairs,
            contacts: _,
            details: details_text,
            buttons,
        } = self.content;

        let paragraphs = body
            .into_iter()
            .enumerate()
            .map(|(i, text)| div().child(selectable(&self.area, i, text)));
        let rows = pairs
            .into_iter()
            .enumerate()
            .map(|(i, (label, value))| {
                let at = body_len + i * 2;
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .text_size(px(12.0))
                    .child(
                        div()
                            .w(PAIR_LABEL_W)
                            .flex_none()
                            .child(selectable(&self.area, at, label)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(text)
                            .font_weight(FontWeight::MEDIUM)
                            .child(selectable(&self.area, at + 1, value)),
                    )
            })
            .collect::<Vec<_>>();
        let pair_block =
            (!rows.is_empty()).then(|| div().flex().flex_col().gap(px(3.0)).children(rows));
        let contact_block = shown.map(|c| {
            div()
                .text_color(text)
                .child(contacts(&c, &self.area, contacts_at))
        });
        let details_block = details_text.map(|text| {
            details(
                (self.id.clone(), "details"),
                text,
                self.details_open,
                self.on_toggle,
                self.on_copy,
                &self.area,
                details_at,
            )
        });
        let footer = buttons
            .into_iter()
            .enumerate()
            .map(|(i, (label, kind))| {
                let on_button = self.on_button.clone();
                Button::new(
                    (self.id.clone(), SharedString::from(format!("button-{i}"))),
                    label,
                    kind,
                )
                .on_click(move |_, window, cx| on_button(i, window, cx))
            })
            .collect();

        dialog(
            title,
            icon,
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .text_color(muted)
                .children(paragraphs)
                .children(pair_block)
                .children(contact_block)
                .children(details_block),
            footer,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(contacts: Option<Contacts>) -> DialogContent {
        DialogContent {
            icon: None,
            title: "Title".into(),
            body: vec!["one".into(), "two".into()],
            pairs: Vec::new(),
            contacts,
            details: Some("technical".into()),
            buttons: vec![("OK".into(), ButtonKind::Ghost)],
        }
    }

    #[test]
    fn the_details_follow_the_paragraphs_and_the_contacts() {
        assert_eq!(details_index(&content(None)), 2);
        // An empty list is not drawn, so it takes no index.
        assert_eq!(details_index(&content(Some(Contacts(vec![])))), 2);
        let listed = Contacts(vec!["a".to_string(), "b".to_string()]);
        // Two paragraphs, the heading and two lines of one text each.
        assert_eq!(details_index(&content(Some(listed))), 5);
    }

    #[test]
    fn a_pair_takes_two_indices_before_the_contacts() {
        let mut with_pairs = content(Some(Contacts(vec!["a".to_string()])));
        with_pairs.pairs = vec![("From".into(), "/a".into()), ("To".into(), "/b".into())];
        assert_eq!(contacts_index(&with_pairs), 6);
        // Two paragraphs, two pairs, the heading and one line.
        assert_eq!(details_index(&with_pairs), 8);
    }
}
