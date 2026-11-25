//! The settings modal and the data-directory move (F1-F6): exactly the four
//! player settings, each applied at once.

mod data_move;
mod slider;

use std::cell::Cell;
use std::rc::Rc;

use equil_core::settings::RamBounds;
use gpui::{
    AnyElement, App, BoxShadow, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled, Window,
    black, div, point, px, rgb,
};

use crate::app::LauncherModel;
use crate::components::{Button, ButtonKind, switch};
use crate::i18n::{Arg, Lang, Localizer, t, t_args};
use crate::icon::{IconName, icon_hover};
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{TypeStyle, size, theme};
pub use data_move::{Failure, MoveFlow, Picked, failure_of, picked};
pub use slider::{
    Mark, TagAnchor, fraction, gb_number, key_value, slider_marks, tag_anchor, value_at,
};
use slider::{SliderSpec, slider};

/// What the settings need between frames.
#[derive(Default)]
pub struct SettingsState {
    area: Option<Entity<SelectionArea>>,
    focus: Option<FocusHandle>,
    /// Whether the slider's thumb is being dragged.
    dragging: Rc<Cell<bool>>,
    pub move_flow: MoveFlow,
}

impl SettingsState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }

    /// The area and the slider's focus, made on first use.
    fn parts(&mut self, cx: &mut App) -> (Entity<SelectionArea>, FocusHandle) {
        let area = self
            .area
            .get_or_insert_with(|| SelectionArea::new(cx))
            .clone();
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        (area, focus)
    }
}

/// What a running game or a small machine takes away (F2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The machine has no more memory than the minimum: nothing to choose.
    pub ram_fixed: bool,
    /// A game runs, so the data folder cannot move.
    pub data_locked: bool,
}

pub fn limits(bounds: &RamBounds, game_running: bool, moving: bool) -> Limits {
    Limits {
        ram_fixed: bounds.is_fixed(),
        data_locked: game_running || moving,
    }
}

/// The modal box of [`Overlay::Settings`](crate::app::Overlay::Settings).
pub fn render(model: &Entity<LauncherModel>, _window: &mut Window, cx: &mut App) -> AnyElement {
    let (area, focus) = model.update(cx, |model, cx| model.settings_ui.parts(cx));
    let (settings, bounds, path, limit, dragging) = {
        let state = model.read(cx);
        (
            state.settings.clone(),
            state.ram,
            state.layout.root().display().to_string(),
            limits(
                &state.ram,
                state.game_running(),
                state.settings_ui.move_flow != MoveFlow::Idle,
            ),
            Rc::clone(&state.settings_ui.dragging),
        )
    };
    let lang = cx
        .try_global::<Localizer>()
        .map_or(Lang::default(), Localizer::lang);
    let t_ = *theme(cx);

    let value = bounds.clamp(settings.ram_mib);
    let tag = t_args(
        cx,
        "settings-ram-value",
        &[("gb", Arg::from(gb_number(value, lang)))],
    );
    let ram_slider = slider(
        SliderSpec {
            bounds,
            value,
            tag: tag.to_string(),
            disabled: limit.ram_fixed,
            focus,
            dragging,
            on_change: {
                let model = model.clone();
                Rc::new(move |mib, _, cx| {
                    model.update(cx, |model, cx| {
                        if model.settings.ram_mib != mib {
                            model.update_settings(|s| s.ram_mib = mib, cx);
                        }
                    });
                })
            },
        },
        cx,
    );

    let text = |index: usize, id: &str| selectable(&area, index, t(cx, id));
    let name = |index: usize, id: &str| {
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(text(index, id))
    };
    let desc = |index: usize, id: &str| {
        div()
            .text_secondary()
            .text_color(t_.muted)
            .mt(px(1.0))
            .child(text(index, id))
    };
    let row = || {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(t_.line)
    };
    let column = || {
        div()
            .flex()
            .flex_col()
            .py(px(12.0))
            .border_t_1()
            .border_color(t_.line)
    };

    let memory = div()
        .flex()
        .flex_col()
        .pt(px(4.0))
        .pb(px(12.0))
        .child(name(1, "settings-ram-name"))
        .child(desc(
            2,
            if limit.ram_fixed {
                "settings-ram-fixed"
            } else {
                "settings-ram-desc"
            },
        ))
        .child(ram_slider);

    let toggle =
        |id: &'static str, on: bool, set: fn(&mut equil_core::settings::Settings, bool)| {
            let model = model.clone();
            switch(id, on, false, move |next, _, cx| {
                model.update(cx, |model, cx| {
                    model.update_settings(|settings| set(settings, next), cx);
                });
            })
        };
    let tray = row()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(name(3, "settings-tray-name"))
                .child(desc(4, "settings-tray-desc")),
        )
        .child(toggle("settings-tray", settings.hide_to_tray, |s, on| {
            s.hide_to_tray = on
        }));
    let debug = row()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(name(5, "settings-debug-name"))
                .child(desc(6, "settings-debug-desc")),
        )
        .child(toggle("settings-debug", settings.debug, |s, on| {
            s.debug = on
        }));

    let change = {
        let model = model.clone();
        Button::new(
            "settings-data-change",
            t(cx, "settings-data-change"),
            ButtonKind::Ghost,
        )
        .small()
        .disabled(limit.data_locked)
        .on_click(move |_, _, cx| {
            model.update(cx, |model, cx| model.choose_data_folder(cx));
        })
    };
    let path_box = div()
        .flex_1()
        .min_w_0()
        .h(size::BUTTON_SM_H)
        .flex()
        .items_center()
        .px(px(10.0))
        .rounded(size::RADIUS_SM)
        .bg(rgb(0x0008_0808))
        .border_1()
        .border_color(rgb(0x002c_2822))
        .text_secondary()
        .text_color(rgb(0x00d8_d2c6))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(selectable(&area, 9, SharedString::from(path)));
    let data = column()
        .child(name(7, "settings-data-name"))
        .child(desc(
            8,
            if limit.data_locked {
                "settings-data-locked"
            } else {
                "settings-data-desc"
            },
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .mt(px(10.0))
                .child(path_box)
                .child(change),
        );

    let close = {
        let model = model.clone();
        div()
            .id("settings-close")
            .group("settings-close")
            .flex()
            .items_center()
            .justify_center()
            .size(size::TITLE_BAR_BUTTON)
            .rounded(size::RADIUS_SM)
            .text_color(t_.muted)
            .cursor_pointer()
            .hover(|style| style.bg(t_.raised))
            .on_click(move |_, _, cx| {
                model.update(cx, |model, cx| model.set_overlay(None, cx));
            })
            .child(icon_hover(IconName::X, t_.muted, t_.text, "settings-close").size(size::ICON_LG))
    };
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(48.0))
        .px(size::DIALOG_PAD)
        .child(
            div()
                .text_dialog_title()
                .child(selectable(&area, 0, t(cx, "settings-title"))),
        )
        .child(close);

    div()
        .w(size::SETTINGS_W)
        .rounded(size::RADIUS_XL)
        .border_1()
        .border_color(t_.line_strong)
        .bg(t_.surface_2)
        .text_color(t_.text)
        .text_body()
        .shadow(vec![BoxShadow {
            color: black().alpha(0.7),
            offset: point(px(0.0), px(14.0)),
            blur_radius: px(40.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(header)
        .child(
            div()
                .flex()
                .flex_col()
                .px(size::DIALOG_PAD)
                .pb(px(6.0))
                .child(memory)
                .child(tray)
                .child(debug)
                .child(data),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(max_mib: u32) -> RamBounds {
        RamBounds {
            min_mib: 1024,
            max_mib,
        }
    }

    #[test]
    fn a_small_machine_fixes_the_ram_and_a_game_locks_the_folder() {
        let fixed = limits(&bounds(1024), true, false);
        assert_eq!(
            fixed,
            Limits {
                ram_fixed: true,
                data_locked: true
            }
        );
        let free = limits(&bounds(8192), false, false);
        assert_eq!(
            free,
            Limits {
                ram_fixed: false,
                data_locked: false
            }
        );
    }

    #[test]
    fn a_running_move_locks_the_folder_too() {
        assert!(limits(&bounds(8192), false, true).data_locked);
        assert!(!limits(&bounds(8192), false, true).ram_fixed);
    }

    #[test]
    fn the_flow_starts_idle() {
        assert_eq!(SettingsState::default().move_flow, MoveFlow::Idle);
        assert!(SettingsState::default().area().is_none());
    }
}
