//! The window's root view: it draws the model. It holds nothing the model
//! cannot rebuild, so the window can be closed and opened again.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, Render, SharedString, Styled, Subscription, Window, div, px,
};

use super::login_layout::{login_layout, splash_layout};
use super::model::{LauncherModel, Notice, Overlay, Route};
use crate::components::{Button, ButtonKind, DialogContent, banner, error_dialog, modal_overlay};
use crate::frame::window_frame;
use crate::screens::{accounts, demo, login, logs, main_screen, settings, start};
use crate::text::selection::{SelectAll, SelectionArea, selectable};
use crate::theme::{TypeStyle, size, theme};

/// The window title: the branding's name, else the backend's, else `fallback`.
pub fn window_title(branding: Option<&str>, meta: Option<&str>, fallback: &str) -> SharedString {
    SharedString::from(branding.or(meta).unwrap_or(fallback).to_owned())
}

/// The title of the window of `model` right now.
pub(super) fn window_title_of(model: &LauncherModel) -> SharedString {
    window_title(
        model.config.branding.name.as_deref(),
        model.meta.as_ref().map(|meta| meta.project.name.as_str()),
        &model.config.project_name,
    )
}

/// The view of the main window.
pub struct Root {
    model: Entity<LauncherModel>,
    focus: FocusHandle,
    /// The banners' texts; the banners sit in the Root, not in a screen.
    notices_area: Entity<SelectionArea>,
    title: SharedString,
    _model_changed: Subscription,
}

impl Root {
    pub fn new(model: Entity<LauncherModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // Ctrl+A is handled on the Root: it is always in the path of a key
        // press once it holds the focus, and a click outside a field gives it
        // the focus back.
        window.focus(&focus, cx);
        let title = window_title_of(model.read(cx));
        let notices_area = SelectionArea::new(cx);
        let subscription = cx.observe(&model, |_, _, cx| cx.notify());
        Self {
            model,
            focus,
            notices_area,
            title,
            _model_changed: subscription,
        }
    }

    fn sync_title(&mut self, window: &mut Window, cx: &App) {
        let title = window_title_of(self.model.read(cx));
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
    }

    /// The screen of the route, framed as its design asks.
    fn screen(&self, route: &Route, window: &mut Window, cx: &mut App) -> AnyElement {
        let model = &self.model;
        // A clone: a plugin gets the model and may read the config through it.
        let config = Rc::clone(&model.read(cx).config);
        model.read(cx).plugin_screen.set(false);
        for plugin in &config.plugins {
            if let Some(screen) = plugin.screen(route, model, window, cx) {
                model.read(cx).plugin_screen.set(true);
                return screen;
            }
        }
        match route {
            Route::Starting => {
                let content = start::render(model, window, cx);
                splash_layout(model, content, window, cx)
            }
            Route::StartFailed(_) => {
                let card = start::render(model, window, cx);
                login_layout(model, card, window, cx)
            }
            Route::DemoSetup => {
                let card = demo::render(model, window, cx);
                login_layout(model, card, window, cx)
            }
            Route::Login(_) => {
                let card = login::render(model, window, cx);
                login_layout(model, card, window, cx)
            }
            Route::Main | Route::Plugin(_) => {
                let banners = self.notices(&model.read(cx).notices.clone());
                main_screen::render(model, banners, window, cx)
            }
            Route::Logs => logs::render(model, window, cx),
        }
    }

    /// The banners, stacked at the top of the main screen's content: 16 px
    /// under the title bar, 6 px apart. None when there is no notice.
    fn notices(&self, notices: &[Notice]) -> Option<AnyElement> {
        if notices.is_empty() {
            return None;
        }
        let model = &self.model;
        let banners = notices.iter().map(|notice| {
            let id = notice.id;
            let actions = notice.action.iter().map(|(label, action)| {
                let (model, action) = (model.clone(), Rc::clone(action));
                Button::new(("notice-action", id), label.clone(), ButtonKind::Secondary)
                    .small()
                    .on_click(move |_, _, cx| {
                        model.update(cx, |model, cx| {
                            model.dismiss_notice(id, cx);
                            action(model, cx);
                        });
                    })
            });
            let on_close = {
                let model = model.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                    model.update(cx, |model, cx| model.dismiss_notice(id, cx));
                }
            };
            banner(
                ("notice", id),
                notice.kind,
                selectable(&self.notices_area, notice_index(id), notice.text.clone()),
                actions.collect(),
                on_close,
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(6.0))
                .px(size::CONTENT_PAD)
                .pt(size::GRID * 2.0)
                .children(banners)
                .into_any_element(),
        )
    }

    /// The panel of an overlay, over the main screen.
    fn overlay(&self, overlay: Overlay, window: &mut Window, cx: &mut App) -> AnyElement {
        let model = &self.model;
        match overlay {
            Overlay::Accounts => {
                let popover = accounts::render_popover(model, window, cx);
                let away = {
                    let model = model.clone();
                    move |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
                        model.update(cx, |model, cx| model.set_overlay(None, cx));
                    }
                };
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .child(
                        div()
                            .id("accounts-away")
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .on_mouse_down(MouseButton::Left, away),
                    )
                    .child(popover)
                    .into_any_element()
            }
            Overlay::AddAccount => {
                let content = login::render_add_account(model, window, cx);
                modal_overlay("add-account-modal", content, None).into_any_element()
            }
            Overlay::Settings => {
                let content = settings::render(model, window, cx);
                modal_overlay("settings-modal", content, None).into_any_element()
            }
        }
    }

    /// The top dialog; those under it wait.
    fn dialog(&self, cx: &App) -> Option<AnyElement> {
        let model = self.model.read(cx);
        let depth = model.dialogs.len().checked_sub(1)?;
        let dialog = model.dialogs.get(depth)?;
        let content: DialogContent = dialog.spec.content.clone();
        let copy = dialog.spec.copy.clone();
        let on_toggle = {
            let model = self.model.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                model.update(cx, |model, cx| model.toggle_dialog_details(depth, cx));
            })
        };
        let on_copy = {
            let model = self.model.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                model.update(cx, |model, cx| model.copy_source(&copy, cx));
            })
        };
        let on_button = {
            let model = self.model.clone();
            Rc::new(move |index: usize, _: &mut Window, cx: &mut App| {
                model.update(cx, |model, cx| model.press_dialog_button(index, cx));
            })
        };
        let card = error_dialog(
            SharedString::from(format!("dialog-{depth}")),
            &content,
            &dialog.area,
            dialog.details_open,
            on_toggle,
            on_copy,
            on_button,
        );
        Some(
            modal_overlay(
                SharedString::from(format!("dialog-modal-{depth}")),
                card,
                None,
            )
            .into_any_element(),
        )
    }
}

/// The index of a notice's text in the notices' selection area. Ids grow in
/// the order the banners stack, which is the reading order.
fn notice_index(id: u64) -> usize {
    usize::try_from(id).unwrap_or(usize::MAX)
}

impl Focusable for Root {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_title(window, cx);
        let t = *theme(cx);
        let (route, overlay) = {
            let model = self.model.read(cx);
            (model.route.clone(), model.overlay)
        };
        let is_main = route.shows_main();
        let screen = self.screen(&route, window, cx);

        let mut root = div()
            .id("equil-root")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                // Ctrl+A selects in the view on top; without one the app-wide
                // handler selects where the pointer last was.
                if let Some(area) = this.model.read(cx).select_all_area() {
                    area.update(cx, |area, cx| area.select_all(cx));
                    cx.stop_propagation();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .text_body()
            .child(screen);

        if is_main && let Some(overlay) = overlay {
            root = root.child(self.overlay(overlay, window, cx));
        }
        if let Some(dialog) = self.dialog(cx) {
            root = root.child(dialog);
        }
        window_frame(root.into_any_element(), window, cx)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui::AppContext as _;

    use super::*;
    use crate::app::test_support;
    use crate::plugin::Plugin;

    /// Draws the plugin route `draws`, when it has one, and counts its asks.
    struct Screens {
        draws: Option<&'static str>,
        asked: AtomicUsize,
    }

    impl Screens {
        fn new(draws: Option<&'static str>) -> Arc<Self> {
            Arc::new(Self {
                draws,
                asked: AtomicUsize::new(0),
            })
        }
    }

    impl Plugin for Screens {
        fn screen(
            &self,
            route: &Route,
            _model: &Entity<LauncherModel>,
            _window: &mut Window,
            _cx: &mut App,
        ) -> Option<AnyElement> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            match (route, self.draws) {
                (Route::Plugin(name), Some(draws)) if name.as_ref() == draws => {
                    Some(div().into_any_element())
                }
                _ => None,
            }
        }
    }

    /// Renders `window` now.
    fn draw(cx: &mut gpui::TestAppContext, window: gpui::WindowHandle<Root>) {
        cx.update_window(window.into(), |_, window, cx| {
            let needed = window.draw(cx);
            needed.clear(cx);
        })
        .unwrap();
    }

    #[gpui::test]
    fn ctrl_a_on_a_plugin_route_follows_who_draws_it(cx: &mut gpui::TestAppContext) {
        let (first, second) = (Screens::new(None), Screens::new(Some("shop")));
        let plugins: Vec<Arc<dyn Plugin>> = vec![first.clone(), second.clone()];
        let (_dir, model) = test_support::model(cx, plugins);
        let window = cx.add_window(|window, cx| Root::new(model.clone(), window, cx));
        let area =
            |cx: &mut gpui::TestAppContext| model.read_with(cx, |model, _| model.select_all_area());

        // The second plugin draws "shop", after the first said None.
        model.update(cx, |model, cx| {
            model.set_route(Route::Plugin("shop".into()), cx)
        });
        draw(cx, window);
        assert!(first.asked.load(Ordering::SeqCst) > 0, "asked first");
        assert!(second.asked.load(Ordering::SeqCst) > 0);
        assert!(model.read_with(cx, |model, _| model.plugin_screen.get()));
        assert!(area(cx).is_none(), "a plugin's screen is left to the app");

        // Nobody draws "other": the main screen shows, and Ctrl+A selects in it.
        model.update(cx, |model, cx| {
            model.set_route(Route::Plugin("other".into()), cx)
        });
        draw(cx, window);
        assert!(!model.read_with(cx, |model, _| model.plugin_screen.get()));
        let main = model.read_with(cx, |model, _| model.main.area());
        assert!(main.is_some(), "the main screen drew");
        assert_eq!(area(cx), main);
    }

    #[test]
    fn the_title_is_the_branding_name_else_the_backends() {
        assert_eq!(window_title(Some("Equil"), Some("Meta"), "app"), "Equil");
        assert_eq!(window_title(None, Some("Meta"), "app"), "Meta");
        assert_eq!(window_title(None, None, "app"), "app");
    }

    #[test]
    fn a_notice_keeps_its_place_in_the_reading_order() {
        assert!(notice_index(1) < notice_index(2));
        assert_eq!(notice_index(7), 7);
    }
}
