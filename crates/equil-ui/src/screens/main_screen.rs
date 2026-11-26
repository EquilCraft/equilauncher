//! The main screen: title bar, server list, content and optional mods
//! (D1-D6, E15, K1, K3).

mod content;
mod servers;
mod title;
mod view;

use std::collections::HashMap;

use equil_core::accounts::AccountsError;
use equil_core::instance::InstanceError;
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, ParentElement, Styled, Task, Window, div,
};
use gpui_tokio::Tokio;

use crate::app::LauncherModel;
use crate::screens::play;
use crate::text::selection::SelectionArea;

pub use self::view::{ModsView, ServerTab};

/// What the main screen needs between frames.
#[derive(Default)]
pub struct MainState {
    /// The open tab of the server list.
    pub tab: ServerTab,
    /// What is known of the manifest of each server, for its mod groups.
    pub mods: HashMap<String, ModsView>,
    /// The texts of the content pane, made on the first frame.
    pub area: Option<Entity<SelectionArea>>,
    /// Grows with every selection, so a late answer of an older one is dropped.
    selection_seq: u64,
    mods_task: Option<Task<()>>,
}

impl MainState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }

    /// Whether the test servers tab is the open one; the server picked
    /// by default comes from the open tab.
    pub fn test_tab_open(&self) -> bool {
        self.tab == ServerTab::Test
    }

    /// Like [`test_tab_open`](Self::test_tab_open) for an account whose
    /// servers are `profiles`: without a test server the tab cannot be open.
    pub fn test_tab_open_in(&self, profiles: &[equil_api::wire::ProfileInfo]) -> bool {
        view::effective_tab(profiles, self.tab) == ServerTab::Test
    }
}

/// The content pane's selection area, made on first use.
fn content_area(model: &Entity<LauncherModel>, cx: &mut App) -> Entity<SelectionArea> {
    if let Some(area) = model.read(cx).main.area.clone() {
        return area;
    }
    let area = SelectionArea::new(cx);
    model.update(cx, |model, _| model.main.area = Some(area.clone()));
    area
}

/// The whole main window: the title bar and the body.
///
/// `banners` stack at the top of the content, right of the server list, or
/// across the window when there is no server.
pub fn render(
    model: &Entity<LauncherModel>,
    banners: Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let area = content_area(model, cx);
    let bar = title::title_bar_of(model, window, cx);
    let has_servers = !model.read(cx).profiles.is_empty();
    let body = if has_servers {
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(servers::sidebar(model, window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .children(banners)
                    .child(content::pane(model, &area, cx))
                    // No fixed height: the E9 note above the footer makes the zone
                    // taller, and the footer keeps its own height.
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .child(play::action_zone(model, window, cx)),
                    ),
            )
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(banners)
            .child(content::empty_state(model, &area, cx))
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(bar)
        .child(body)
        .into_any_element()
}

impl LauncherModel {
    /// The selected server changed: read what the content shows for it.
    ///
    /// The tab follows the selection, and the manifest is read once for it;
    /// the answer of an older selection is dropped.
    pub fn on_profile_selected(&mut self, cx: &mut Context<Self>) {
        self.main.tab =
            view::tab_for_selection(&self.profiles, self.selected.as_deref(), self.main.tab);
        self.load_mods(cx);
        cx.notify();
    }

    /// Reads the manifest of the selected server again after a failure.
    pub fn retry_mods(&mut self, cx: &mut Context<Self>) {
        self.load_mods(cx);
        cx.notify();
    }

    /// Opens the other tab of the server list; the selection stays.
    pub fn set_server_tab(&mut self, tab: ServerTab, cx: &mut Context<Self>) {
        self.main.tab = view::effective_tab(&self.profiles, tab);
        cx.notify();
    }

    /// Switches the optional mod group `group` of `profile` on or off for the
    /// next Play. A server in use keeps its files, so it ignores this.
    pub fn set_mod(&mut self, profile: &str, group: &str, on: bool, cx: &mut Context<Self>) {
        if view::mods_locked(&self.games, profile) {
            return;
        }
        self.update_settings(
            |settings| {
                settings
                    .mods
                    .entry(profile.to_owned())
                    .or_default()
                    .insert(group.to_owned(), on);
            },
            cx,
        );
    }

    fn load_mods(&mut self, cx: &mut Context<Self>) {
        self.main.selection_seq += 1;
        self.main.mods_task = None;
        let (Some(id), Some(account), Some(core)) = (
            self.selected.clone(),
            self.current.clone(),
            self.core.as_ref(),
        ) else {
            return;
        };
        // A copy already read stays on screen while the fresh one is fetched.
        let shown = matches!(self.main.mods.get(&id), Some(ModsView::Loaded(_)));
        if !shown {
            self.main.mods.insert(id.clone(), ModsView::Loading);
        }
        let seq = self.main.selection_seq;
        let (instance, profile) = (core.instance.clone(), id.clone());
        let uuid = account.info().uuid;
        let read = Tokio::spawn(cx, async move {
            instance.view_manifest(&account, &profile).await
        });
        self.main.mods_task = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |model, cx| {
                if model.main.selection_seq != seq {
                    return;
                }
                model.mods_read(&id, uuid, result, cx);
            })
            .ok();
        }));
    }

    fn mods_read(
        &mut self,
        id: &str,
        account: uuid::Uuid,
        result: Result<
            Result<equil_core::instance::ManifestView, InstanceError>,
            gpui_tokio::JoinError,
        >,
        cx: &mut Context<Self>,
    ) {
        let outcome = match result {
            Ok(Ok(view)) => ModsView::Loaded(Box::new(view)),
            Ok(Err(error)) => {
                if matches!(
                    error,
                    InstanceError::Accounts(AccountsError::SessionExpired)
                ) {
                    self.session_ended(account, cx);
                }
                self.failed_mods(id, &error.to_string())
            }
            Err(error) => self.failed_mods(id, &error.to_string()),
        };
        self.main.mods.insert(id.to_owned(), outcome);
        cx.notify();
    }

    /// A failed read keeps a copy that was already shown.
    fn failed_mods(&self, id: &str, text: &str) -> ModsView {
        tracing::warn!("cannot read the mod groups of {id}: {text}");
        match self.main.mods.get(id) {
            Some(shown @ ModsView::Loaded(_)) => shown.clone(),
            _ => ModsView::Failed,
        }
    }
}
