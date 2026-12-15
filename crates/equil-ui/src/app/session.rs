//! Accounts and servers: which account is in use, the servers it sees and
//! the one selected.

use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use equil_api::client::ApiClient;
use equil_api::wire::ProfileInfo;
use equil_core::accounts::{AccountsError, ActiveAccount};
use gpui::{App, AppContext as _, Context, Task};
use gpui_tokio::{JoinError, Tokio};
use uuid::Uuid;

use super::model::{LauncherModel, LoginReason, ModelAction, Notice, Route, StartError};
use crate::components::NoteKind;
use crate::i18n::{t, t_args};
use crate::plugin::run_profile_hooks;

/// The server to show: the current one if the account still sees it, else the
/// one remembered from the last run, else the first of the open tab.
pub fn choose_selection(
    profiles: &[ProfileInfo],
    current: Option<&str>,
    remembered: Option<&str>,
    test_tab_open: bool,
) -> Option<String> {
    let listed = |id: &&str| profiles.iter().any(|profile| profile.id == **id);
    current
        .filter(listed)
        .or(remembered.filter(listed))
        .map(str::to_owned)
        .or_else(|| {
            profiles
                .iter()
                .find(|profile| profile.test == test_tab_open)
                .map(|profile| profile.id.clone())
        })
}

/// The servers `account` sees, asking the backend now.
async fn list_profiles(
    api: &ApiClient,
    account: &ActiveAccount,
) -> Result<Vec<ProfileInfo>, AccountsError> {
    account
        .authorized(|token| {
            let api = api.clone();
            async move { api.profiles(&token).await }
        })
        .await
}

/// Whether the banner of the ended session of `uuid` is still on screen, so a
/// second report of the same end adds no second banner.
fn session_banner_shown(notices: &[Notice], banners: &HashMap<Uuid, u64>, uuid: Uuid) -> bool {
    banners
        .get(&uuid)
        .is_some_and(|id| notices.iter().any(|notice| notice.id == *id))
}

/// A tokio task's result with its failure folded into the account errors.
pub(crate) fn joined<T>(
    result: Result<Result<T, AccountsError>, JoinError>,
) -> Result<T, AccountsError> {
    result.unwrap_or_else(|error| Err(AccountsError::Io(io::Error::other(error))))
}

impl LauncherModel {
    /// The servers `account` sees. Runs on the tokio runtime.
    pub fn fetch_profiles(
        &self,
        account: &ActiveAccount,
        cx: &App,
    ) -> Task<Result<Vec<ProfileInfo>, AccountsError>> {
        let Some(core) = &self.core else {
            return Task::ready(Err(AccountsError::Io(io::Error::other(
                "the launcher is not connected",
            ))));
        };
        let (api, account) = (core.api.clone(), account.clone());
        let task = Tokio::spawn(cx, async move { list_profiles(&api, &account).await });
        cx.background_spawn(async move { joined(task.await) })
    }

    /// Makes `account` the one in use, with the servers it sees: remembers it,
    /// keeps or picks the selected server and shows the main screen.
    pub fn apply_account(
        &mut self,
        account: ActiveAccount,
        mut profiles: Vec<ProfileInfo>,
        cx: &mut Context<Self>,
    ) {
        let uuid = account.info().uuid;
        // It just signed in.
        for row in self.accounts.iter_mut().filter(|row| row.info.uuid == uuid) {
            row.needs_login = false;
        }
        let config = Rc::clone(&self.config);
        run_profile_hooks(&config.plugins, account.info(), &mut profiles);
        self.current = Some(account);
        self.update_settings(|settings| settings.account = Some(uuid), cx);
        self.profiles = profiles;
        self.selected = choose_selection(
            &self.profiles,
            self.selected.as_deref(),
            self.settings.profile.as_deref(),
            self.main.test_tab_open_in(&self.profiles),
        );
        self.set_route(Route::Main, cx);
        self.on_profile_selected(cx);
    }

    /// Uses an account that is signed in: asks for its servers, then applies it.
    pub fn use_account(&mut self, account: ActiveAccount, cx: &mut Context<Self>) {
        let uuid = account.info().uuid;
        let fetched = self.fetch_profiles(&account, cx);
        self.account_task = Some(cx.spawn(async move |this, cx| {
            let result = fetched.await;
            this.update(cx, |model, cx| match result {
                Ok(profiles) => model.apply_account(account, profiles, cx),
                Err(error) => {
                    model.login_use_failed(&error, cx);
                    if matches!(error, AccountsError::SessionExpired) {
                        model.session_ended(uuid, cx);
                    } else {
                        model.account_failed(&error, cx);
                    }
                }
            })
            .ok();
        }));
    }

    /// Switches to the saved account `uuid`. A running game is not touched.
    pub fn switch_account(&mut self, uuid: Uuid, cx: &mut Context<Self>) {
        let Some(core) = &self.core else {
            return;
        };
        let (accounts, api) = (core.accounts.clone(), core.api.clone());
        let task = Tokio::spawn(cx, async move {
            let account = accounts.activate(uuid).await?;
            let profiles = list_profiles(&api, &account).await?;
            Ok::<_, AccountsError>((account, profiles))
        });
        self.account_task = Some(cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            this.update(cx, |model, cx| match result {
                Ok((account, profiles)) => {
                    model.reload_accounts(cx);
                    model.apply_account(account, profiles, cx);
                }
                Err(AccountsError::SessionExpired) => model.session_ended(uuid, cx),
                Err(error) => model.account_failed(&error, cx),
            })
            .ok();
        }));
    }

    /// The saved session of `uuid` ended: its row needs a login. For the
    /// account in use the player is told, with a way to log in.
    pub fn session_ended(&mut self, uuid: Uuid, cx: &mut Context<Self>) {
        for row in self.accounts.iter_mut().filter(|row| row.info.uuid == uuid) {
            row.needs_login = true;
        }
        if let Some(current) = self
            .current
            .as_ref()
            .filter(|account| account.info().uuid == uuid)
            .filter(|_| !session_banner_shown(&self.notices, &self.session_notices, uuid))
        {
            let name = current.info().username.clone();
            let text = t_args(cx, "common-session-ended", &[("name", name.into())]);
            let action: ModelAction = Rc::new(move |model, cx| {
                model.set_route(Route::Login(LoginReason::SessionEnded(uuid)), cx);
            });
            let id = self.push_notice(
                NoteKind::Info,
                text,
                Some((t(cx, "common-log-in"), action)),
                cx,
            );
            self.session_notices.insert(uuid, id);
        }
        cx.notify();
    }

    /// An account call failed for another reason than an ended session: at
    /// start the start error replaces the screen, later it is a banner.
    pub(super) fn account_failed(&mut self, error: &AccountsError, cx: &mut Context<Self>) {
        if self.current.is_none() {
            let start = StartError::from_accounts(error, self.last_contacts());
            self.set_route(Route::StartFailed(start), cx);
        } else {
            self.push_notice(NoteKind::Error, error.to_string(), None, cx);
        }
    }

    /// Asks the backend for the servers of the account in use again. The main
    /// screen stays; the selection moves only when its server is gone.
    pub fn reload_profiles(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.current.clone() else {
            return;
        };
        let uuid = account.info().uuid;
        let fetched = self.fetch_profiles(&account, cx);
        self.profiles_task = Some(cx.spawn(async move |this, cx| {
            let result = fetched.await;
            this.update(cx, |model, cx| match result {
                Ok(profiles) => model.set_profiles(profiles, cx),
                Err(AccountsError::SessionExpired) => model.session_ended(uuid, cx),
                Err(error) => model.account_failed(&error, cx),
            })
            .ok();
        }));
    }

    fn set_profiles(&mut self, mut profiles: Vec<ProfileInfo>, cx: &mut Context<Self>) {
        if let Some(account) = &self.current {
            run_profile_hooks(&self.config.plugins, account.info(), &mut profiles);
        }
        let before = self.selected.clone();
        self.profiles = profiles;
        self.selected = choose_selection(
            &self.profiles,
            self.selected.as_deref(),
            self.settings.profile.as_deref(),
            self.main.test_tab_open_in(&self.profiles),
        );
        cx.notify();
        if self.selected != before {
            self.on_profile_selected(cx);
        }
    }

    /// The player picked a server.
    pub fn select_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(id) || !self.profiles.iter().any(|p| p.id == id) {
            return;
        }
        self.selected = Some(id.to_owned());
        self.update_settings(|settings| settings.profile = Some(id.to_owned()), cx);
        self.on_profile_selected(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::push_into;
    use super::*;

    #[test]
    fn one_ended_session_has_one_banner() {
        let (mut notices, mut next) = (Vec::new(), 0);
        let mut banners = HashMap::new();
        let (alex, steve) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert!(!session_banner_shown(&notices, &banners, alex));
        let id = push_into(
            &mut notices,
            &mut next,
            NoteKind::Info,
            "ended".into(),
            None,
        );
        banners.insert(alex, id);
        assert!(session_banner_shown(&notices, &banners, alex));
        // Another account has its own banner.
        assert!(!session_banner_shown(&notices, &banners, steve));
        // Once the player closed it, a new end is told again.
        notices.retain(|notice| notice.id != id);
        assert!(!session_banner_shown(&notices, &banners, alex));
    }

    fn profile(id: &str, test: bool) -> ProfileInfo {
        ProfileInfo {
            id: id.to_owned(),
            name: id.to_owned(),
            description: None,
            version: None,
            test,
            maintenance: false,
            maintenance_message: None,
            // Tests never open it.
            manifest_url: "https://example.org/".parse().unwrap(),
        }
    }

    fn list() -> Vec<ProfileInfo> {
        vec![
            profile("survival", false),
            profile("industrial", false),
            profile("sandbox", true),
        ]
    }

    #[test]
    fn a_listed_selection_is_kept() {
        let chosen = choose_selection(&list(), Some("industrial"), None, false);
        assert_eq!(chosen.as_deref(), Some("industrial"));
    }

    #[test]
    fn a_gone_selection_gives_the_first_server_of_the_open_tab() {
        let chosen = choose_selection(&list(), Some("gone"), None, false);
        assert_eq!(chosen.as_deref(), Some("survival"));
        let chosen = choose_selection(&list(), None, None, true);
        assert_eq!(chosen.as_deref(), Some("sandbox"));
    }

    #[test]
    fn the_remembered_server_is_used_when_nothing_is_selected() {
        let chosen = choose_selection(&list(), None, Some("industrial"), false);
        assert_eq!(chosen.as_deref(), Some("industrial"));
        let chosen = choose_selection(&list(), None, Some("gone"), false);
        assert_eq!(chosen.as_deref(), Some("survival"));
    }

    #[test]
    fn no_servers_select_nothing() {
        assert_eq!(choose_selection(&[], Some("survival"), None, false), None);
        let only_test = [profile("sandbox", true)];
        assert_eq!(choose_selection(&only_test, None, None, false), None);
    }
}
