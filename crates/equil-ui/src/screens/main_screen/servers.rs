//! The server list (D1, D6, E15): tabs when the account sees test servers,
//! one card per server, and the heads of the accounts playing it.

use equil_api::wire::ProfileInfo;
use gpui::{
    AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use uuid::Uuid;

use super::view::{ServerTab, effective_tab, players_of, servers_dimmed, servers_of, tabs_shown};
use crate::app::LauncherModel;
use crate::components::{TagKind, head, tag};
use crate::i18n::t;
use crate::theme::{Theme, TypeStyle, mix, size, theme};

/// How much of the gold tints the selected card, over its ordinary fill.
const SELECTED_TINT: f32 = 0.07;
/// The side of a head in the list; the ring adds 2 px on every side.
const HEAD_PX: f32 = 16.0;
/// Where the heads end, from the card's right edge.
const HEADS_RIGHT: f32 = 8.0;

/// The width of `count` overlapping heads with their rings: the heads are
/// 5 px over each other, measured on their faces.
pub(super) fn heads_width(count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let ring = f32::from(size::HEAD_RING) * 2.0;
    let step = HEAD_PX - f32::from(size::HEAD_OVERLAP);
    HEAD_PX + ring + step * (count - 1) as f32
}

/// The fill of the selected card.
fn selected_fill(t: &Theme) -> Hsla {
    mix(t.surface, t.gold, SELECTED_TINT)
}

/// The 220 px list: the tabs on top when there are test servers, the cards
/// of the open tab under them.
pub(super) fn sidebar(
    model: &Entity<LauncherModel>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t_ = *theme(cx);
    let (profiles, selected, open, games, dimmed) = {
        let state = model.read(cx);
        let current = state.current.as_ref().map(|account| account.info().uuid);
        (
            state.profiles.clone(),
            state.selected.clone(),
            effective_tab(&state.profiles, state.main.tab),
            state.games.clone(),
            servers_dimmed(&state.games, state.selected.as_deref(), current),
        )
    };
    let tabs = tabs_shown(&profiles).then(|| tab_bar(model, open, cx));
    let cards: Vec<AnyElement> = servers_of(&profiles, open)
        .into_iter()
        .enumerate()
        .map(|(index, profile)| {
            let players = players_of(&games, &profile.id);
            let selected = selected.as_deref() == Some(profile.id.as_str());
            card(model, index, profile, selected, &players, window, cx)
        })
        .collect();
    let has_tabs = tabs.is_some();
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(size::SERVER_LIST_W)
        .h_full()
        .bg(t_.side)
        .border_r_1()
        .border_color(t_.line)
        .children(tabs)
        .child(
            div()
                .id("server-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .gap(size::SERVER_CARD_GAP)
                .p(size::SERVER_LIST_PAD)
                // The tab bar leaves 2 px under its line.
                .when(has_tabs, |list| list.pt(px(2.0)))
                // The server syncs (E2-E6); the cards stay clickable.
                .when(dimmed, |list| list.opacity(0.5))
                .children(cards),
        )
        .into_any_element()
}

fn tab_bar(model: &Entity<LauncherModel>, open: ServerTab, cx: &App) -> AnyElement {
    let t_ = *theme(cx);
    let tab = |index: usize, which: ServerTab, label: SharedString| {
        let on = open == which;
        let model = model.clone();
        div()
            .id(("server-tab", index))
            .flex()
            .items_center()
            .h_full()
            .text_secondary()
            .font_weight(FontWeight::MEDIUM)
            .border_b_2()
            .cursor_pointer()
            .when(on, |el| el.text_color(t_.gold_text).border_color(t_.gold))
            .when(!on, |el| {
                el.text_color(t_.muted)
                    .border_color(gpui::transparent_black())
                    .hover(move |s| s.text_color(t_.text))
            })
            .on_click(move |_, _, cx| {
                model.update(cx, |model, cx| model.set_server_tab(which, cx));
            })
            .child(label)
    };
    div()
        .flex()
        .flex_row()
        .flex_none()
        .gap(px(16.0))
        .h(size::TAB_H)
        .px(px(16.0))
        .mb(px(2.0))
        .border_b_1()
        .border_color(t_.line)
        .child(tab(0, ServerTab::Servers, t(cx, "main-tab-servers")))
        .child(tab(1, ServerTab::Test, t(cx, "main-tab-test")))
        .into_any_element()
}

fn card(
    model: &Entity<LauncherModel>,
    index: usize,
    profile: &ProfileInfo,
    selected: bool,
    players: &[Uuid],
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t_ = *theme(cx);
    let id = profile.id.clone();
    let group = SharedString::from(format!("server-card-{index}"));
    let name_color = if selected { t_.gold_text } else { t_.text };
    let fill = selected_fill(&t_);

    let name = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .text_body()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(name_color)
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(profile.name.clone()),
        )
        .when(profile.test, |el| {
            el.child(tag(t(cx, "main-test-tag"), TagKind::Test))
        })
        .when(profile.maintenance, |el| {
            el.child(tag(t(cx, "main-maintenance-tag"), TagKind::Maintenance))
        });
    let text = div()
        .flex()
        .flex_col()
        .justify_center()
        .min_w_0()
        .child(name)
        .children(profile.version.clone().map(|version| {
            div()
                .mt(px(1.0))
                .text_small()
                .text_color(t_.muted)
                .child(version)
        }));

    let heads = (!players.is_empty()).then(|| {
        let ring_hover = t_.raised;
        let ring = if selected { fill } else { t_.surface };
        let faces: Vec<AnyElement> = players
            .iter()
            .enumerate()
            .map(|(i, uuid)| {
                let source = model.update(cx, |model, cx| {
                    model.head(*uuid, HEAD_PX as u32, window, cx)
                });
                div()
                    .flex_none()
                    .p(size::HEAD_RING)
                    .rounded(px(HEAD_PX / 5.0) + size::HEAD_RING)
                    .bg(ring)
                    .when(!selected, |el| {
                        el.group_hover(group.clone(), move |s| s.bg(ring_hover))
                    })
                    .when(i > 0, |el| {
                        el.ml(px(
                            -(f32::from(size::HEAD_OVERLAP) + f32::from(size::HEAD_RING) * 2.0)
                        ))
                    })
                    .child(head(source, px(HEAD_PX), None))
                    .into_any_element()
            })
            .collect();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(HEADS_RIGHT - f32::from(size::HEAD_RING)))
            .flex()
            .flex_row()
            .items_center()
            .children(faces)
    });

    let model = model.clone();
    div()
        .id(("server-card", index))
        .group(group)
        .relative()
        .flex()
        .flex_col()
        .justify_center()
        .flex_none()
        .h(size::SERVER_CARD_H)
        .px(px(7.0))
        .rounded(size::RADIUS_MD)
        .border_1()
        .cursor_pointer()
        .when(selected, |el| el.bg(fill).border_color(t_.gold_tint_35))
        .when(!selected, |el| {
            el.bg(t_.surface)
                .border_color(t_.line)
                .hover(move |s| s.bg(t_.raised).border_color(t_.line_strong))
        })
        .when(!players.is_empty(), |el| {
            el.pr(px(heads_width(players.len()) + HEADS_RIGHT
                - f32::from(size::HEAD_RING)
                + 4.0))
        })
        .on_click(move |_, _, cx| {
            let id = id.clone();
            model.update(cx, |model, cx| model.select_profile(&id, cx));
        })
        .child(text)
        .children(heads)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Rgba;

    #[test]
    fn a_stack_of_heads_overlaps_by_five_pixels() {
        assert_eq!(heads_width(0), 0.0);
        // One head: 16 px and its 2 px rings.
        assert_eq!(heads_width(1), 20.0);
        // Each next head adds 16 - 5 = 11 px.
        assert_eq!(heads_width(2), 31.0);
        assert_eq!(heads_width(3), 42.0);
    }

    #[test]
    fn the_selected_fill_is_the_mockups_tint_of_the_surface() {
        let t = Theme::default();
        let got = Rgba::from(selected_fill(&t));
        let want = gpui::rgb(0x1a160d);
        for (g, w) in [(got.r, want.r), (got.g, want.g), (got.b, want.b)] {
            assert!((g - w).abs() < 0.01, "{got:?} vs {want:?}");
        }
    }
}
