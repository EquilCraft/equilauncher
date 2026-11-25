//! The title bar of the main window (K1, K3): the brand on the left; "Логи",
//! the account chip and the settings button on the right.

use equil_core::games::GameView;
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, Window, div, px,
};

use crate::app::{LauncherModel, Overlay, Route, close_handler, window_title};
use crate::components::{brand_mark, demo_badge};
use crate::frame::title_bar;
use crate::i18n::t;
use crate::icon::{IconName, icon};
use crate::screens::accounts;
use crate::theme::{TypeStyle, size, theme};

/// How many games have a console. "Логи" shows while there is at least one,
/// and a count when there are several.
pub(super) fn console_count(games: &[GameView]) -> usize {
    games.iter().filter(|game| game.log.is_some()).count()
}

/// Whether the count tag shows: only with more than one console.
pub(super) fn shows_count(consoles: usize) -> bool {
    consoles > 1
}

pub(super) fn title_bar_of(
    model: &Entity<LauncherModel>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (branding, name, consoles, settings_open) = {
        let state = model.read(cx);
        (
            state.config.branding.clone(),
            window_title(
                state.config.branding.name.as_deref(),
                state.meta.as_ref().map(|meta| meta.project.name.as_str()),
                &state.config.project_name,
            ),
            console_count(&state.games),
            state.overlay == Some(Overlay::Settings),
        )
    };
    let left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .child(brand_mark(&branding, px(18.0), window))
        .child(
            div()
                .text_body()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .children(demo_badge(&branding, cx))
        .into_any_element();

    let right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .children((consoles > 0).then(|| logs_button(model, consoles, cx)))
        .child(accounts::account_chip(model, window, cx))
        .child(settings_button(model, settings_open, cx))
        .into_any_element();
    title_bar(left, right, close_handler(model), window, cx)
}

fn logs_button(model: &Entity<LauncherModel>, consoles: usize, cx: &App) -> AnyElement {
    let t_ = *theme(cx);
    let model = model.clone();
    let count = shows_count(consoles).then(|| {
        div()
            .flex_none()
            .min_w(px(16.0))
            .h(px(16.0))
            .px(px(4.0))
            .rounded(px(8.0))
            .bg(t_.raised)
            .border_1()
            .border_color(t_.line_strong)
            .text_color(t_.text)
            .text_size(px(10.5))
            .line_height(px(14.0))
            .text_center()
            .tnum()
            .child(consoles.to_string())
    });
    div()
        .id("title-logs")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(size::TITLE_BAR_BUTTON)
        .px(px(10.0))
        .rounded(size::RADIUS_SM)
        .border_1()
        .border_color(t_.line)
        .text_color(t_.text)
        .text_size(px(12.5))
        .line_height(px(16.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(t_.raised).border_color(t_.line_strong))
        .on_click(move |_, _, cx| {
            model.update(cx, |model, cx| model.set_route(Route::Logs, cx));
        })
        .child(div().text_color(t_.muted).child(icon(IconName::Terminal)))
        .child(t(cx, "main-logs"))
        .children(count)
        .into_any_element()
}

fn settings_button(model: &Entity<LauncherModel>, open: bool, cx: &App) -> AnyElement {
    let t_ = *theme(cx);
    let model = model.clone();
    let (fg, line, fill) = if open {
        (t_.gold, t_.gold_tint_35, t_.gold_tint_7)
    } else {
        (t_.muted, t_.line, gpui::transparent_black())
    };
    div()
        .id("title-settings")
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .size(size::TITLE_BAR_BUTTON)
        .rounded(size::RADIUS_SM)
        .border_1()
        .border_color(line)
        .bg(fill)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.border_color(t_.line_strong))
        .on_click(move |_, _, cx| {
            model.update(cx, |model, cx| {
                model.set_overlay(Some(Overlay::Settings), cx)
            });
        })
        .child(icon(IconName::Settings).size(size::ICON_LG))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use equil_core::download::Progress;
    use equil_core::game_log::GameLog;
    use equil_core::games::{GameKey, GameView};
    use equil_core::instance::PlayPhase;
    use uuid::Uuid;

    use super::*;

    fn game(console: bool) -> GameView {
        GameView {
            key: GameKey {
                profile_id: "p".to_owned(),
                account: Uuid::from_u128(1),
            },
            profile_name: "p".to_owned(),
            username: "u".to_owned(),
            phase: PlayPhase::Running,
            progress: Progress::default(),
            log: console.then(GameLog::default),
            end: None,
        }
    }

    #[test]
    fn only_games_with_a_console_count() {
        assert_eq!(console_count(&[]), 0);
        assert_eq!(console_count(&[game(false)]), 0);
        assert_eq!(console_count(&[game(true), game(false), game(true)]), 2);
    }

    #[test]
    fn the_count_shows_from_two_consoles() {
        assert!(!shows_count(0));
        assert!(!shows_count(1));
        assert!(shows_count(2));
    }
}
