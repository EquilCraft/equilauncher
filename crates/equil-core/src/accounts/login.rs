//! The server-driven login: the backend decides the steps, we relay them.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use equil_api::wire::{Account, LoginRequest, LoginResponse, Step, Tokens};

use super::{AccountInfo, AccountsError, ActiveAccount, Shared, refresh_key, store};

/// What the backend wants next.
#[derive(Debug)]
pub enum LoginProgress {
    /// Show this step, then call [`LoginFlow::submit`] (or, for an external
    /// step, [`LoginFlow::poll`] every `poll_interval`).
    Step(Box<Step>),
    Done(ActiveAccount),
}

/// One login attempt.
pub struct LoginFlow {
    shared: Arc<Shared>,
    flow: Option<String>,
}

impl fmt::Debug for LoginFlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginFlow")
            .field("flow", &self.flow)
            .finish_non_exhaustive()
    }
}

impl LoginFlow {
    pub(super) fn new(shared: Arc<Shared>) -> Self {
        Self { shared, flow: None }
    }

    /// The first call: no flow and no values.
    pub async fn start(&mut self) -> Result<LoginProgress, AccountsError> {
        self.flow = None;
        self.call(BTreeMap::new()).await
    }

    /// Answers the current step with the entered field values by field id.
    pub async fn submit(
        &mut self,
        values: BTreeMap<String, String>,
    ) -> Result<LoginProgress, AccountsError> {
        if self.flow.is_none() {
            return Err(AccountsError::NotStarted);
        }
        self.call(values).await
    }

    /// Asks again for an `external` step: the same call with no values.
    pub async fn poll(&mut self) -> Result<LoginProgress, AccountsError> {
        self.submit(BTreeMap::new()).await
    }

    async fn call(
        &mut self,
        values: BTreeMap<String, String>,
    ) -> Result<LoginProgress, AccountsError> {
        let request = LoginRequest {
            flow: self.flow.clone(),
            values,
        };
        match self.shared.api.login(&request).await? {
            LoginResponse::Step { flow, step } => {
                self.flow = Some(flow);
                Ok(LoginProgress::Step(Box::new(step)))
            }
            LoginResponse::Done { tokens, account } => {
                self.flow = None;
                self.finish(tokens, account).await.map(LoginProgress::Done)
            }
        }
    }

    /// Stores the account: a known uuid is updated, a new one needs room.
    async fn finish(
        &self,
        tokens: Tokens,
        account: Account,
    ) -> Result<ActiveAccount, AccountsError> {
        let shared = &self.shared;
        let info = AccountInfo {
            uuid: account.uuid,
            username: account.username,
            skin_url: account.skin_url,
        };
        let has_room = {
            let _lock = shared.lock().await?;
            let mut accounts = shared.list()?;
            let has_room = match accounts.iter().position(|a| a.uuid == info.uuid) {
                Some(index) => {
                    accounts[index] = info.clone();
                    true
                }
                None if accounts.len() >= shared.max_accounts => false,
                None => {
                    accounts.push(info.clone());
                    true
                }
            };
            if has_room {
                let key = refresh_key(info.uuid);
                shared.secret_set(&key, &tokens.refresh_token).await?;
                if let Err(error) = store::save(&shared.accounts_path(), &accounts) {
                    // Do not keep a token nobody can find.
                    let _ = shared.secret_delete(&key).await;
                    return Err(error);
                }
            }
            has_room
        };
        if !has_room {
            shared
                .logout_quietly(&tokens.access_token, &tokens.refresh_token)
                .await;
            return Err(AccountsError::TooManyAccounts {
                max: shared.max_accounts,
            });
        }
        Ok(shared.active(info, Some(&tokens)))
    }
}
