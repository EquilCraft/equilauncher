//! The splash and the start errors (B1, G1-G3), and the walk from launch to
//! the login or the main screen.

pub(super) mod view;

use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::Meta;
use equil_core::accounts::{AccountInfo, Accounts, AccountsError, ActiveAccount};
use gpui::{AnyElement, App, Context, Entity, IntoElement, Task, Window, div};
use gpui_tokio::{JoinError, Tokio};
use uuid::Uuid;

use crate::app::{LauncherModel, LoginReason, Mode, Route, StartError, StartErrorKind};
use crate::screens::demo;
use crate::text::selection::SelectionArea;
use view::{CardAction, ErrorCard, error_card, parts, splash};

/// What the start screen needs between frames.
#[derive(Default)]
pub struct StartState {
    area: Option<Entity<SelectionArea>>,
    /// The technical text of the error card is open.
    details_open: bool,
    /// The walk from launch to the first screen; dropping it cancels it.
    pub(super) task: Option<Task<()>>,
}

impl StartState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }

    fn area_entity(&mut self, cx: &mut App) -> Entity<SelectionArea> {
        self.area
            .get_or_insert_with(|| SelectionArea::new(cx))
            .clone()
    }
}

/// The splash on [`Route::Starting`], the error card on
/// [`Route::StartFailed`].
pub fn render(model: &Entity<LauncherModel>, window: &mut Window, cx: &mut App) -> AnyElement {
    let area = model.update(cx, |model, cx| model.start.area_entity(cx));
    let (route, details_open) = {
        let model = model.read(cx);
        (model.route.clone(), model.start.details_open)
    };
    match route {
        Route::Starting => splash(model, &area, window, cx),
        Route::StartFailed(error) => {
            let card = match error.kind {
                StartErrorKind::KeyChanged => demo::key_changed_card(&error, cx),
                _ => failure_card(&error, cx),
            };
            error_card(model, &area, details_open, card, cx)
        }
        _ => div().into_any_element(),
    }
}

/// The card of a failed backend call: G1, G2, G3.
fn failure_card(error: &StartError, cx: &App) -> ErrorCard {
    let (icon, title, body) = parts(&error.kind);
    ErrorCard {
        icon,
        title: crate::i18n::t(cx, title),
        body,
        contacts: error.contacts.clone(),
        details: error.details.clone().map(Into::into),
        action: CardAction::Retry,
    }
}

/// What the walk found out about the account to use.
enum Opened {
    NoAccount,
    SessionEnded(Uuid),
    Account(ActiveAccount),
}

struct Begun {
    meta: Meta,
    opened: Opened,
}

enum Failure {
    Meta(ClientError),
    Accounts(AccountsError),
}

/// The account to use: the one used last, else the first.
pub fn pick_account(accounts: &[AccountInfo], remembered: Option<Uuid>) -> Option<Uuid> {
    remembered
        .filter(|uuid| accounts.iter().any(|account| account.uuid == *uuid))
        .or_else(|| accounts.first().map(|account| account.uuid))
}

/// Asks `/meta`, picks the account and refreshes its session.
async fn open_session(
    api: &ApiClient,
    accounts: &Accounts,
    remembered: Option<Uuid>,
) -> Result<Begun, Failure> {
    let meta = api.meta().await.map_err(Failure::Meta)?;
    let list = accounts.list().map_err(Failure::Accounts)?;
    let Some(uuid) = pick_account(&list, remembered) else {
        return Ok(Begun {
            meta,
            opened: Opened::NoAccount,
        });
    };
    let opened = match accounts.activate(uuid).await {
        Ok(account) => Opened::Account(account),
        Err(AccountsError::SessionExpired) => Opened::SessionEnded(uuid),
        Err(error) => return Err(Failure::Accounts(error)),
    };
    Ok(Begun { meta, opened })
}

/// A start error for a tokio task that died.
pub(super) fn join_failed(
    error: &JoinError,
    contacts: equil_format::contacts::Contacts,
) -> StartError {
    StartError {
        kind: StartErrorKind::Server,
        contacts,
        details: Some(error.to_string()),
    }
}

impl LauncherModel {
    /// Begins the connection: `connect`, the current account, the profiles. It
    /// runs at start-up and again after the data directory moved, and is what
    /// "Повторить" does.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.start.task = None;
        self.start.details_open = false;
        self.set_route(Route::Starting, cx);
        let config = std::rc::Rc::clone(&self.config);
        match &config.mode {
            Mode::Demo => self.demo_start(cx),
            Mode::Project(core_config) => {
                let task = self.open_secrets(core_config.clone(), cx, Self::connected);
                self.start.task = Some(task);
            }
        }
    }

    /// What follows `connect`: the first request, or the failure screen.
    pub(super) fn connected(&mut self, result: Result<(), StartError>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => self.begin(cx),
            Err(error) => self.set_route(Route::StartFailed(error), cx),
        }
    }

    /// Asks the backend, then picks and opens the account. The splash stays
    /// until the first screen is known.
    pub fn begin(&mut self, cx: &mut Context<Self>) {
        let Some(core) = &self.core else {
            return;
        };
        let (api, accounts) = (core.api.clone(), core.accounts.clone());
        let remembered = self.settings.account;
        self.set_route(Route::Starting, cx);
        let work = Tokio::spawn(cx, async move {
            open_session(&api, &accounts, remembered).await
        });
        self.start.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |model, cx| model.opened(result, cx)).ok();
        }));
    }

    fn opened(
        &mut self,
        result: Result<Result<Begun, Failure>, JoinError>,
        cx: &mut Context<Self>,
    ) {
        let contacts = self.last_contacts();
        let begun = match result {
            Ok(Ok(begun)) => begun,
            Ok(Err(Failure::Meta(error))) => {
                let error = StartError::from_client(&error, contacts);
                return self.set_route(Route::StartFailed(error), cx);
            }
            Ok(Err(Failure::Accounts(error))) => {
                let error = StartError::from_accounts(&error, contacts);
                return self.set_route(Route::StartFailed(error), cx);
            }
            Err(error) => {
                let error = join_failed(&error, contacts);
                return self.set_route(Route::StartFailed(error), cx);
            }
        };
        self.meta = Some(begun.meta);
        self.reload_accounts(cx);
        match begun.opened {
            Opened::NoAccount => self.set_route(Route::Login(LoginReason::NoAccount), cx),
            Opened::SessionEnded(uuid) => self.login_after_session(uuid, cx),
            Opened::Account(account) => self.open_profiles(account, cx),
        }
    }

    /// The saved session of `uuid` is dead: its row needs a login, and the
    /// login is shown with that reason.
    fn login_after_session(&mut self, uuid: Uuid, cx: &mut Context<Self>) {
        self.session_ended(uuid, cx);
        self.set_route(Route::Login(LoginReason::SessionEnded(uuid)), cx);
    }

    /// Asks the servers of the account that signed in and shows the main
    /// screen.
    fn open_profiles(&mut self, account: ActiveAccount, cx: &mut Context<Self>) {
        let uuid = account.info().uuid;
        let fetched = self.fetch_profiles(&account, cx);
        self.start.task = Some(cx.spawn(async move |this, cx| {
            let result = fetched.await;
            this.update(cx, |model, cx| match result {
                Ok(profiles) => model.apply_account(account, profiles, cx),
                Err(AccountsError::SessionExpired) => model.login_after_session(uuid, cx),
                Err(error) => {
                    let error = StartError::from_accounts(&error, model.last_contacts());
                    model.set_route(Route::StartFailed(error), cx);
                }
            })
            .ok();
        }));
    }

    /// Opens or closes the technical text of the error card.
    pub fn toggle_start_details(&mut self, cx: &mut Context<Self>) {
        self.start.details_open = !self.start.details_open;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(byte: u128) -> AccountInfo {
        AccountInfo {
            uuid: Uuid::from_u128(byte),
            username: format!("player{byte}"),
            skin_url: None,
        }
    }

    #[test]
    fn the_remembered_account_is_used_if_it_is_still_saved() {
        let list = [account(1), account(2), account(3)];
        assert_eq!(
            pick_account(&list, Some(Uuid::from_u128(2))),
            Some(Uuid::from_u128(2))
        );
    }

    #[test]
    fn without_a_remembered_account_the_first_is_used() {
        let list = [account(1), account(2)];
        assert_eq!(pick_account(&list, None), Some(Uuid::from_u128(1)));
        assert_eq!(
            pick_account(&list, Some(Uuid::from_u128(9))),
            Some(Uuid::from_u128(1))
        );
    }

    #[test]
    fn no_accounts_pick_nothing() {
        assert_eq!(pick_account(&[], Some(Uuid::from_u128(1))), None);
    }

    #[test]
    fn a_spec_mismatch_and_a_garbled_answer_are_server_errors_with_the_reason() {
        use equil_format::contacts::Contacts;
        let mismatch = ClientError::SpecMismatch {
            backend: 2,
            launcher: 1,
        };
        let error = StartError::from_client(&mismatch, Contacts::default());
        assert_eq!(error.kind, StartErrorKind::Server);
        assert_eq!(error.details, Some(mismatch.to_string()));
        let garbled = ClientError::Decode("eof".to_owned());
        let error = StartError::from_client(&garbled, Contacts::default());
        assert_eq!(error.kind, StartErrorKind::Server);
        assert_eq!(error.details, Some(garbled.to_string()));
    }
}
