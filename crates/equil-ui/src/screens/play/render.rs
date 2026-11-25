//! The action zone's elements: the status, Cancel or Close, and the Play
//! button in each of its looks.

use gpui::{
    AnyElement, App, BoxShadow, CursorStyle, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    linear_color_stop, linear_gradient, point, px, relative, rgb,
};

use super::view::{Busy, PlayButton, PlayView, Player, Side, Status, join_names};
use crate::app::{LauncherModel, Overlay};
use crate::components::{Button, ButtonKind, HeadSource, NoteKind, head, note, spinner};
use crate::i18n::{Arg, Lang, Localizer, format_size, format_speed, t, t_args};
use crate::icon::{IconName, icon};
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{Theme, TypeStyle, size, theme};

/// The status line of the other players: "Играет Steve", "Играют Steve и Alex".
pub fn others_line(localizer: &Localizer, names: &[String]) -> SharedString {
    let and = localizer.get("play-and");
    localizer.get_args(
        "play-others",
        &[
            (
                "count",
                Arg::Num(i64::try_from(names.len()).unwrap_or(i64::MAX)),
            ),
            ("names", Arg::from(join_names(names, &and))),
        ],
    )
}

/// The done and total sizes for "301,4 из 812,0 МБ": the unit is written once
/// when both share it.
pub fn size_pair(done: u64, total: u64, lang: Lang) -> (String, String) {
    let (done, total) = (format_size(done, lang), format_size(total, lang));
    let unit = |text: &str| text.rsplit_once(' ').map(|(_, unit)| unit.to_owned());
    match (unit(&done), unit(&total)) {
        (Some(a), Some(b)) if a == b => {
            let number = done.rsplit_once(' ').map_or(done.as_str(), |(n, _)| n);
            (number.to_owned(), total)
        }
        _ => (done, total),
    }
}

/// The heads of the players that the status shows, in order.
fn status_players(status: &Status) -> &[Player] {
    match status {
        Status::Others(players) => players,
        Status::AlreadyPlays(player) => std::slice::from_ref(player),
        _ => &[],
    }
}

/// The action zone of the main screen.
pub fn action_zone(model: &Entity<LauncherModel>, window: &mut Window, cx: &mut App) -> AnyElement {
    let area = model.update(cx, |model, cx| model.play.area_or_create(cx));
    let gathered = model.update(cx, |model, cx| {
        let key = model.selected_key()?;
        let games = model.active_games(&key.profile_id);
        let view = play_view_of(model, &games);
        let exit_error = model.play.exit_error_shown(&key);
        let heads: Vec<HeadSource> = status_players(&view.status)
            .iter()
            .map(|player| model.head(player.account, 20, window, cx))
            .collect();
        Some((view, heads, exit_error, model.config.language))
    });
    let Some((view, heads, exit_error, lang)) = gathered else {
        return div().into_any_element();
    };
    let t = *theme(cx);

    let status = status_element(&view.status, heads, &area, lang, &t, cx);
    let side = match view.side {
        Side::None => None,
        Side::Cancel => Some(side_button(model, "play-cancel", false, cx)),
        Side::Close => Some(side_button(model, "play-close", true, cx)),
    };
    let on_play = {
        let model = model.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| model.play(cx));
        }
    };
    let play = play_button(&view.button, &t, cx, on_play);

    let footer = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(16.0))
        .h(size::ACTION_ZONE_H)
        .px(size::CONTENT_PAD)
        .border_t_1()
        .border_color(t.line)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .children(status),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(size::GRID)
                .children(side)
                .child(play),
        );

    div()
        .flex()
        .flex_col()
        .flex_none()
        .children(exit_error.then(|| exit_error_note(model, &area, cx)))
        .child(footer)
        .into_any_element()
}

fn play_view_of(model: &LauncherModel, games: &[&equil_core::games::GameView]) -> PlayView {
    let current = model.current.as_ref().map(|account| account.info().uuid);
    let cancelling = model
        .selected_key()
        .is_some_and(|key| model.play.is_cancelling(&key));
    super::view::play_view(model.update_ready, current, games, cancelling)
}

/// E9: the red line above the zone, with the way to the settings.
fn exit_error_note(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    cx: &App,
) -> AnyElement {
    let to_settings = {
        let model = model.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| {
                model.set_overlay(Some(Overlay::Settings), cx);
            });
        }
    };
    let row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(selectable(area, 0, t(cx, "play-exit-error"))),
        )
        .child(
            Button::new(
                "play-exit-settings",
                t(cx, "play-settings"),
                ButtonKind::Secondary,
            )
            .small()
            .on_click(to_settings),
        );
    div()
        .px(size::CONTENT_PAD)
        .pb(px(12.0))
        .child(note(NoteKind::Error, IconName::AlertCircle, row))
        .into_any_element()
}

fn side_button(
    model: &Entity<LauncherModel>,
    label: &'static str,
    close: bool,
    cx: &App,
) -> AnyElement {
    let model = model.clone();
    Button::new(
        if close { "play-close" } else { "play-cancel" },
        t(cx, label),
        ButtonKind::Ghost,
    )
    .on_click(move |_, _, cx| {
        model.update(cx, |model, cx| {
            if close {
                model.close_game(cx);
            } else {
                model.cancel_play(cx);
            }
        });
    })
    .into_any_element()
}

/// The left side: heads, a spinner or nothing, then one or two lines.
fn status_element(
    status: &Status,
    heads: Vec<HeadSource>,
    area: &Entity<SelectionArea>,
    lang: Lang,
    colors: &Theme,
    cx: &App,
) -> Vec<AnyElement> {
    let line = |index: usize, text: SharedString| {
        div()
            .whitespace_nowrap()
            .font_weight(FontWeight::MEDIUM)
            .child(selectable(area, index, text))
    };
    let stack = |heads: Vec<HeadSource>| {
        let heads = heads.into_iter().enumerate().map(|(i, source)| {
            let el = div().child(head(source, size::HEAD_MD, Some(colors.bg)));
            if i == 0 {
                el
            } else {
                el.ml(-size::HEAD_OVERLAP)
            }
        });
        div().flex().flex_row().flex_none().children(heads)
    };
    let one_line = |text: SharedString| {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(line(1, text))
            .into_any_element()
    };
    match status {
        Status::None => Vec::new(),
        Status::CheckingUpdates => vec![
            div()
                .flex_none()
                .child(spinner(size::ICON, colors.muted))
                .into_any_element(),
            one_line(t(cx, "play-checking-updates")),
        ],
        Status::Others(players) => {
            let names: Vec<String> = players.iter().map(|p| p.name.clone()).collect();
            let text = cx
                .try_global::<Localizer>()
                .map_or_else(SharedString::default, |localizer| {
                    others_line(localizer, &names)
                });
            vec![stack(heads).into_any_element(), one_line(text)]
        }
        Status::AlreadyPlays(player) => vec![
            stack(heads).into_any_element(),
            one_line(t_args(
                cx,
                "play-already",
                &[("name", Arg::from(player.name.clone()))],
            )),
        ],
        Status::Downloading {
            done,
            total,
            bytes_per_sec,
        } => {
            let (done, total) = size_pair(*done, *total, lang);
            let bytes = t_args(
                cx,
                "play-downloaded",
                &[("done", Arg::from(done)), ("total", Arg::from(total))],
            );
            let speed = SharedString::from(format_speed(*bytes_per_sec, lang));
            vec![
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(line(1, t(cx, "play-downloading")))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(12.0))
                            .whitespace_nowrap()
                            .text_secondary()
                            .tnum()
                            .text_color(colors.muted)
                            .child(selectable(area, 2, bytes))
                            .child(selectable(area, 3, speed)),
                    )
                    .into_any_element(),
            ]
        }
        Status::WaitingForLock => vec![one_line(t(cx, "play-waiting-lock"))],
    }
}

/// The Play button, 168 x 40, in the look of its state.
fn play_button(
    button: &PlayButton,
    colors: &Theme,
    cx: &App,
    on_play: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let base = div()
        .id("play-button")
        .relative()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(size::GRID)
        .w(size::PLAY_W)
        .h(size::PLAY_H)
        .rounded(size::RADIUS_LG)
        .text_size(px(14.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::BOLD);
    // Busy and progress share one dark gold-outlined look.
    let busy_base = |base: gpui::Stateful<gpui::Div>| {
        base.bg(rgb(0x000d_0b07))
            .border_1()
            .border_color(colors.gold_tint_35)
            .text_color(colors.gold_text)
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor(CursorStyle::default())
    };
    match button {
        PlayButton::Ready => base
            .bg(colors.gold)
            .text_color(colors.bg)
            .cursor_pointer()
            .shadow(glow(colors.gold))
            .on_click(on_play)
            .child(icon(IconName::Play, colors.bg).size(size::ICON))
            .child(t(cx, "play-ready"))
            .into_any_element(),
        PlayButton::Disabled => base
            .bg(rgb(0x0012_1212))
            .border_1()
            .border_color(colors.line)
            .text_color(rgb(0x006f_6b65))
            .cursor(CursorStyle::OperationNotAllowed)
            .child(icon(IconName::Play, rgb(0x006f_6b65).into()).size(size::ICON))
            .child(t(cx, "play-ready"))
            .into_any_element(),
        PlayButton::Busy(busy) => busy_base(base)
            .child(spinner(size::ICON, colors.gold_text))
            .child(t(cx, busy_id(*busy)))
            .into_any_element(),
        PlayButton::Progress { percent } => {
            let fill = linear_gradient(
                90.0,
                linear_color_stop(colors.gold.alpha(0.08), 0.0),
                linear_color_stop(colors.gold.alpha(0.34), 1.0),
            );
            busy_base(base)
                .overflow_hidden()
                .justify_end()
                .px(px(14.0))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(f32::from(*percent) / 100.0))
                        .bg(fill),
                )
                .child(div().relative().text_size(px(14.0)).tnum().child(t_args(
                    cx,
                    "play-percent",
                    &[("n", Arg::Num(i64::from(*percent)))],
                )))
                .into_any_element()
        }
        PlayButton::Running => base
            .bg(colors.green.alpha(0.08))
            .border_1()
            .border_color(colors.green.alpha(0.35))
            .text_color(rgb(0x00cd_f7b8))
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor(CursorStyle::default())
            .child(div().size(px(6.0)).rounded_full().bg(colors.green))
            .child(t(cx, "play-in-game"))
            .into_any_element(),
    }
}

fn busy_id(busy: Busy) -> &'static str {
    match busy {
        Busy::Preparing => "play-preparing",
        Busy::Checking => "play-checking",
        Busy::Waiting => "play-waiting",
        Busy::Starting => "play-starting",
    }
}

/// `0 0 16px gold at 36 %` and `0 0 32px gold at 16 %`.
fn glow(gold: Hsla) -> Vec<BoxShadow> {
    [(16.0, 0.36), (32.0, 0.16)]
        .into_iter()
        .map(|(blur, alpha)| BoxShadow {
            color: gold.alpha(alpha),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
            inset: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use equil_core::download::Progress;

    use super::*;
    use crate::i18n::Lang;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_status_names_one_player_or_several_in_russian() {
        let ru = Localizer::new(Lang::Ru);
        assert_eq!(others_line(&ru, &names(&["Steve"])), "Играет Steve");
        assert_eq!(
            others_line(&ru, &names(&["Steve", "Alex"])),
            "Играют Steve и Alex"
        );
        assert_eq!(
            others_line(&ru, &names(&["Steve", "Alex", "Nox"])),
            "Играют Steve, Alex и Nox"
        );
    }

    #[test]
    fn the_status_names_one_player_or_several_in_english() {
        let en = Localizer::new(Lang::En);
        assert_eq!(others_line(&en, &names(&["Steve"])), "Steve is playing");
        assert_eq!(
            others_line(&en, &names(&["Steve", "Alex"])),
            "Steve and Alex are playing"
        );
    }

    #[test]
    fn the_download_line_and_the_percent_follow_the_mockup() {
        let ru = Localizer::new(Lang::Ru);
        let progress = Progress {
            total_bytes: 812 * 1024 * 1024,
            done_bytes: 316_030_362,
            bytes_per_sec: 13_002_342,
        };
        let (done, total) = size_pair(progress.done_bytes, progress.total_bytes, Lang::Ru);
        let line = ru.get_args(
            "play-downloaded",
            &[("done", Arg::from(done)), ("total", Arg::from(total))],
        );
        assert_eq!(line, "301,4 из 812,0 МБ");
        assert_eq!(format_speed(progress.bytes_per_sec, Lang::Ru), "12,4 МБ/с");
        assert_eq!(ru.get_args("play-percent", &[("n", Arg::Num(37))]), "37 %");
    }

    #[test]
    fn a_size_pair_with_different_units_keeps_both() {
        let mb = 1024 * 1024;
        assert_eq!(
            size_pair(900 * mb, 1200 * mb, Lang::En),
            ("900.0 MB".to_owned(), "1.2 GB".to_owned())
        );
        assert_eq!(
            size_pair(301 * mb, 812 * mb, Lang::En),
            ("301.0".to_owned(), "812.0 MB".to_owned())
        );
    }

    #[test]
    fn the_already_playing_line_names_the_account() {
        let en = Localizer::new(Lang::En);
        let ru = Localizer::new(Lang::Ru);
        let name = [("name", Arg::from("Steve"))];
        assert_eq!(
            en.get_args("play-already", &name),
            "Steve already plays on this server"
        );
        assert_eq!(
            ru.get_args("play-already", &name),
            "Steve уже играет на этом сервере"
        );
    }
}
