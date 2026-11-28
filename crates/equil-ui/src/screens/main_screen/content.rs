//! The content of the selected server (D1-D5): its name and version, and the
//! optional mods as one grouped list of switches.

use equil_api::wire::ProfileInfo;
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};

use super::view::{Maintenance, ModRow, ModsBody, maintenance_of, mods_body, mods_locked};
use crate::app::{LauncherModel, Overlay};
use crate::components::{Button, ButtonKind, NoteKind, TagKind, note, switch, tag};
use crate::i18n::{Arg, t, t_args};
use crate::icon::IconName;
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{TypeStyle, size, theme};

/// The skeleton rows of D2: the widths of the name and the description bars.
const SKELETON: [(f32, f32); 2] = [(112.0, 210.0), (84.0, 160.0)];
/// The fill of a skeleton bar.
const SKELETON_FILL: u32 = 0x0014_1312;

/// The server's name and version, and its mods.
pub(super) fn pane(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    cx: &mut App,
) -> AnyElement {
    let t_ = *theme(cx);
    let (profile, view, choices, locked) = {
        let state = model.read(cx);
        let profile: Option<ProfileInfo> = state
            .selected
            .as_deref()
            .and_then(|id| state.profiles.iter().find(|p| p.id == id))
            .cloned();
        let id = profile.as_ref().map(|p| p.id.clone());
        (
            profile,
            id.as_ref().and_then(|id| state.main.mods.get(id)).cloned(),
            id.as_ref()
                .and_then(|id| state.settings.mods.get(id))
                .cloned(),
            id.as_ref().is_some_and(|id| mods_locked(&state.games, id)),
        )
    };
    let Some(profile) = profile else {
        return div().flex_1().into_any_element();
    };
    let body = mods_body(view.as_ref(), choices.as_ref());

    let mut next = 0;
    let mut take = || {
        let index = next;
        next += 1;
        index
    };
    let title = div().text_title().text_color(t_.ivory).child(selectable(
        area,
        take(),
        profile.name.clone(),
    ));
    let version = (profile.version.is_some() || profile.test).then(|| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .mt(px(2.0))
            .text_secondary()
            .text_color(t_.muted)
            .children(
                profile
                    .version
                    .clone()
                    .map(|version| selectable(area, take(), version)),
            )
            .when(profile.test, |el| {
                el.child(
                    div()
                        .ml(px(if profile.version.is_some() { 8.0 } else { 0.0 }))
                        .child(tag(t(cx, "main-test-tag"), TagKind::Test)),
                )
            })
    });
    let maintenance = maintenance_of(&profile).map(|maintenance| {
        let text = match maintenance {
            Maintenance::Message(text) => text.into(),
            Maintenance::Default => t(cx, "main-maintenance-default"),
        };
        div().mt(px(16.0)).child(note(
            NoteKind::Warning,
            IconName::AlertTriangle,
            selectable(area, take(), text),
        ))
    });
    let mods = match body {
        ModsBody::Hidden => None,
        other => Some(mods_section(
            model,
            area,
            &profile.id,
            other,
            locked,
            &mut take,
            cx,
        )),
    };

    div()
        .id("main-content")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(size::CONTENT_PAD)
        .pt(px(24.0))
        .pb(px(16.0))
        .child(title)
        .children(version)
        .children(maintenance)
        .children(mods)
        .into_any_element()
}

fn mods_section(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    profile: &str,
    body: ModsBody,
    locked: bool,
    take: &mut impl FnMut() -> usize,
    cx: &mut App,
) -> AnyElement {
    let t_ = *theme(cx);
    let heading = div()
        .mb(px(8.0))
        .text_secondary()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t_.muted)
        .child(selectable(area, take(), t(cx, "main-mods-heading")));
    let content = match body {
        ModsBody::Loading => skeleton(cx),
        ModsBody::Failed => failure(model, area, take(), cx),
        ModsBody::Rows(rows) => mod_list(model, area, profile, &rows, locked, take, cx),
        ModsBody::Hidden => div().into_any_element(),
    };
    div()
        .mt(px(24.0))
        .child(heading)
        .child(content)
        .into_any_element()
}

fn list_frame(cx: &App) -> gpui::Div {
    let t_ = theme(cx);
    div()
        .flex()
        .flex_col()
        .border_1()
        .border_color(t_.line)
        .rounded(size::RADIUS_LG)
        .bg(t_.surface)
        .overflow_hidden()
}

/// D2: grey bars where the names and descriptions will be.
fn skeleton(cx: &App) -> AnyElement {
    let t_ = *theme(cx);
    let bar = |w: f32, h: f32| {
        div()
            .w(px(w))
            .h(px(h))
            .rounded(px(4.0))
            .bg(gpui::rgb(SKELETON_FILL))
    };
    let rows = SKELETON.iter().enumerate().map(|(i, (name, desc))| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .min_h(size::MOD_ROW_H)
            .px(px(12.0))
            .py(px(6.0))
            .when(i > 0, |el| el.border_t_1().border_color(t_.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(bar(*name, 8.0))
                    .child(div().mt(px(8.0)).child(bar(*desc, 6.0))),
            )
            .child(switch(("mod-placeholder", i), false, true, |_, _, _| {}))
    });
    list_frame(cx).children(rows).into_any_element()
}

/// D4: no manifest could be read, and there is no copy of one.
fn failure(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    index: usize,
    cx: &App,
) -> AnyElement {
    let model = model.clone();
    let retry = Button::new(
        "mods-retry",
        t(cx, "main-mods-retry"),
        ButtonKind::Secondary,
    )
    .small()
    .on_click(move |_, _, cx| {
        model.update(cx, |model, cx| model.retry_mods(cx));
    });
    let content = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(selectable(area, index, t(cx, "main-mods-error"))),
        )
        .child(retry);
    note(NoteKind::Error, IconName::AlertCircle, content).into_any_element()
}

/// The groups as one list of switches, dimmed as a whole while `locked`.
fn mod_list(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    profile: &str,
    rows: &[ModRow],
    locked: bool,
    take: &mut impl FnMut() -> usize,
    cx: &App,
) -> AnyElement {
    let t_ = *theme(cx);
    let items = rows.iter().enumerate().map(|(i, row)| {
        let (model, profile, group) = (model.clone(), profile.to_owned(), row.id.clone());
        let text = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_body()
                    .font_weight(FontWeight::MEDIUM)
                    .child(selectable(area, take(), row.name.clone())),
            )
            .children(row.description.clone().map(|description| {
                div()
                    .text_secondary()
                    .text_color(t_.muted)
                    .child(selectable(area, take(), description))
            }));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .min_h(size::MOD_ROW_H)
            .px(px(12.0))
            .py(px(6.0))
            .when(i > 0, |el| el.border_t_1().border_color(t_.line))
            .child(text)
            .child(switch(("mod", i), row.on, locked, move |on, _, cx| {
                model.update(cx, |model, cx| model.set_mod(&profile, &group, on, cx));
            }))
    });
    list_frame(cx)
        .when(locked, |el| el.opacity(0.5))
        .children(items)
        .into_any_element()
}

/// D5: the account sees no server.
pub(super) fn empty_state(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    cx: &App,
) -> AnyElement {
    let t_ = *theme(cx);
    let name = model
        .read(cx)
        .current
        .as_ref()
        .map(|account| account.info().username.clone())
        .unwrap_or_default();
    let switch_account = {
        let model = model.clone();
        Button::new(
            "empty-switch",
            t(cx, "main-empty-switch"),
            ButtonKind::Secondary,
        )
        .on_click(move |_, _, cx| {
            model.update(cx, |model, cx| {
                model.set_overlay(Some(Overlay::Accounts), cx)
            });
        })
    };
    let body = t_args(cx, "main-empty-body", &[("name", Arg::from(name))]);
    div()
        .id("main-empty")
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .pb(px(24.0))
                .text_center()
                .child(div().mb(px(6.0)).text_heading().child(selectable(
                    area,
                    0,
                    t(cx, "main-empty-title"),
                )))
                .child(
                    div()
                        .text_body()
                        .text_color(t_.muted)
                        .child(selectable(area, 1, body)),
                )
                .child(div().mt(px(20.0)).child(switch_account)),
        )
        .into_any_element()
}
