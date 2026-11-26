//! The admin's contacts, from the manifest: a heading and one line per
//! contact, its `[text](url)` links clickable.

use equil_format::contacts::{ContactPart, Contacts};
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};

use crate::i18n::t;
#[cfg(test)]
use crate::text::selection::copied_text;
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{TypeStyle, theme};

/// The number of selectable texts [`contacts`] uses: the heading and one per
/// part of every line. Callers continue their own indices after them.
pub fn text_count(contacts: &Contacts) -> usize {
    1 + contacts.lines().iter().map(Vec::len).sum::<usize>()
}

/// "Contact the administration" and one line per contact. Links open in the
/// system's handler; they come only from the manifest. The texts take
/// [`text_count`] indices of `area`, from `first_index`.
pub fn contacts(
    contacts: &Contacts,
    area: &Entity<SelectionArea>,
    first_index: usize,
) -> AnyElement {
    ContactsBlock {
        lines: contacts.lines(),
        area: area.clone(),
        first_index,
    }
    .into_any_element()
}

/// The text of a part of a line and whether it continues the line before it:
/// the parts of a line copy as one line, as they read.
fn text_and_join(part_no: usize, part: &ContactPart) -> (String, bool) {
    let (ContactPart::Text(text) | ContactPart::Link { text, .. }) = part;
    (text.clone(), part_no > 0)
}

#[derive(IntoElement)]
struct ContactsBlock {
    lines: Vec<Vec<ContactPart>>,
    area: Entity<SelectionArea>,
    first_index: usize,
}

impl RenderOnce for ContactsBlock {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = theme(cx);
        let mut index = self.first_index;
        let heading = div()
            .text_secondary()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(colors.muted)
            .mb(px(2.0))
            .child(selectable(
                &self.area,
                index,
                t(cx, "common-contact-admins"),
            ));
        index += 1;

        let mut rows = Vec::new();
        for (line_no, parts) in self.lines.into_iter().enumerate() {
            let mut row = div().flex().flex_row().flex_wrap().text_body();
            for (part_no, part) in parts.into_iter().enumerate() {
                let (text, joined) = text_and_join(part_no, &part);
                let text = selectable(&self.area, index, text);
                let text = if joined { text.joined() } else { text };
                row = row.child(match part {
                    ContactPart::Text(_) => text.into_any_element(),
                    ContactPart::Link { url, .. } => div()
                        .id(SharedString::from(format!("contact-{line_no}-{part_no}")))
                        .cursor_pointer()
                        .text_color(colors.gold_text)
                        .underline()
                        .text_decoration_color(colors.gold_tint_35)
                        .on_click(move |_, _, _| {
                            // There is no place to show a failure to start the handler.
                            if let Err(err) = open::that_detached(&url) {
                                tracing::warn!("cannot open a contact link: {err}");
                            }
                        })
                        .child(text)
                        .into_any_element(),
                });
                index += 1;
            }
            rows.push(row);
        }

        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(colors.line)
            .child(heading)
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What copying all of `lines` gives, with the joins the block paints.
    fn copied(lines: &[&str]) -> String {
        let contacts = Contacts(lines.iter().map(|l| (*l).to_owned()).collect());
        let parts: Vec<(String, bool)> = contacts
            .lines()
            .into_iter()
            .flat_map(|line| {
                line.iter()
                    .enumerate()
                    .map(|(part_no, part)| text_and_join(part_no, part))
                    .collect::<Vec<_>>()
            })
            .collect();
        copied_text(parts.iter().map(|(t, j)| (t.as_str(), *j))).unwrap_or_default()
    }

    #[test]
    fn a_contact_line_copies_as_it_reads() {
        assert_eq!(
            copied(&[
                "Discord: [our server](https://discord.example/x)",
                "Mail [me](mailto:a@b.example) or call"
            ]),
            "Discord: our server\nMail me or call"
        );
        assert_eq!(
            copied(&["Discord: [наш сервер](https://discord.example/x)", "plain"]),
            "Discord: наш сервер\nplain"
        );
    }

    #[test]
    fn one_index_per_text_and_the_heading() {
        let none = Contacts(vec![]);
        assert_eq!(text_count(&none), 1);
        let some = Contacts(vec![
            "Discord: [наш сервер](https://discord.example/x)".to_string(),
            "plain".to_string(),
        ]);
        // Heading, "Discord: ", the link, "plain".
        assert_eq!(text_count(&some), 4);
    }
}
