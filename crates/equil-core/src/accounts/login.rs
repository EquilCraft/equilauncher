//! The server-driven login: the backend decides the steps, we relay them.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use equil_api::client::ClientError;
use equil_api::wire::{Account, FieldKind, LoginRequest, LoginResponse, Step, StepKind, Tokens};

use super::{AccountInfo, AccountsError, ActiveAccount, Shared, refresh_key, store};

/// What the backend wants next.
#[derive(Debug)]
pub enum LoginProgress {
    /// Show this step, then call [`LoginFlow::submit`]. While it is on screen,
    /// also call [`LoginFlow::poll`] every `poll_interval` when it is an
    /// `external` step or a `form` step that carries one. A `form` with a
    /// `poll_interval` and no fields has nothing to submit: only its polls
    /// answer it.
    Step(Box<Step>),
    Done(ActiveAccount),
}

/// One login attempt.
pub struct LoginFlow {
    shared: Arc<Shared>,
    flow: Option<String>,
    /// The fields of the form that the call without a flow answered, while the
    /// flow is still on it.
    first_form: Option<Vec<(String, FieldKind)>>,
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
        Self {
            shared,
            flow: None,
            first_form: None,
        }
    }

    /// The first call: no flow and no values.
    pub async fn start(&mut self) -> Result<LoginProgress, AccountsError> {
        self.flow = None;
        self.first_form = None;
        self.call(None, BTreeMap::new()).await
    }

    /// Answers the current step with the entered field values by field id.
    ///
    /// A `400` to the first form most likely means that its flow has expired:
    /// a launcher kept in the tray shows the form for hours. The flow is then
    /// started again, once, and the new first form gets the same values when
    /// it asks for the same fields; else its step is the answer.
    pub async fn submit(
        &mut self,
        values: BTreeMap<String, String>,
    ) -> Result<LoginProgress, AccountsError> {
        let flow = self.flow.clone().ok_or(AccountsError::NotStarted)?;
        let Some(fields) = self.first_form.clone() else {
            return self.call(Some(flow), values).await;
        };
        match self.call(Some(flow), values.clone()).await {
            Err(refusal) if is_bad_request(&refusal) => {
                self.start_again(&fields, values, refusal).await
            }
            answer => answer,
        }
    }

    /// Asks again for the step on screen: the same call with no values. Used
    /// for an `external` step and for a `form` step that carries a
    /// `poll_interval`. A poll never starts the flow again.
    pub async fn poll(&mut self) -> Result<LoginProgress, AccountsError> {
        let flow = self.flow.clone().ok_or(AccountsError::NotStarted)?;
        self.call(Some(flow), BTreeMap::new()).await
    }

    /// See [`Self::submit`]. When the backend does not start a new flow, the
    /// `refusal` is the answer and the old flow stays.
    async fn start_again(
        &mut self,
        fields: &[(String, FieldKind)],
        values: BTreeMap<String, String>,
        refusal: AccountsError,
    ) -> Result<LoginProgress, AccountsError> {
        let started = match self.call(None, BTreeMap::new()).await {
            Ok(started) => started,
            Err(AccountsError::Api(_)) => return Err(refusal),
            Err(other) => return Err(other),
        };
        if self.first_form.as_deref() == Some(fields)
            && let Some(flow) = self.flow.clone()
        {
            return self.call(Some(flow), values).await;
        }
        Ok(started)
    }

    /// One call of the flow. The state changes only with an answer: a failed
    /// call leaves the flow where it was.
    async fn call(
        &mut self,
        flow: Option<String>,
        values: BTreeMap<String, String>,
    ) -> Result<LoginProgress, AccountsError> {
        let first = flow.is_none();
        let request = LoginRequest { flow, values };
        match self.shared.api.login(&request).await? {
            LoginResponse::Step { flow, step } => {
                self.flow = Some(flow);
                // The flow stays on its first form while the backend answers
                // it again, as a poll or a re-ask does.
                self.first_form = form_fields(&step)
                    .filter(|fields| first || self.first_form.as_ref() == Some(fields));
                Ok(LoginProgress::Step(Box::new(step)))
            }
            LoginResponse::Done { tokens, account } => {
                self.flow = None;
                self.first_form = None;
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

/// The id and kind of every field of a `form` step.
fn form_fields(step: &Step) -> Option<Vec<(String, FieldKind)>> {
    (step.kind == StepKind::Form).then(|| {
        step.fields
            .iter()
            .map(|field| (field.id.clone(), field.kind))
            .collect()
    })
}

/// A `400`: the backend does not know the flow, or the call is malformed.
fn is_bad_request(error: &AccountsError) -> bool {
    matches!(
        error,
        AccountsError::Api(
            ClientError::Api { status: 400, .. } | ClientError::Status { status: 400 }
        )
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use equil_api::client::ApiClient;
    use equil_publisher::serve::{ServeOptions, spawn};

    use super::*;
    use crate::accounts::{Accounts, MemoryStore};

    #[tokio::test]
    async fn a_flow_that_serve_memory_no_longer_knows_is_started_again() {
        let storage = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let server = spawn(ServeOptions {
            storage_dir: storage.path().to_owned(),
            bind: "127.0.0.1:0".parse().unwrap(),
            extra_step: None,
            access_ttl: Duration::from_secs(900),
            session_ttl: Duration::from_secs(300),
            testers: BTreeSet::new(),
            ref_key_ttl: Duration::from_secs(300),
        })
        .await
        .unwrap();
        let api = ApiClient::new(server.base_url.clone()).unwrap();
        let accounts = Accounts::new(api, data.path().to_owned(), Arc::new(MemoryStore::new()), 3);
        let mut flow = accounts.begin_login();
        flow.start().await.unwrap();
        // As after hours in the tray: the backend has forgotten the flow.
        flow.flow = Some("f-gone".to_owned());

        let values = [("username", "Steve"), ("password", "pw")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let LoginProgress::Done(active) = flow.submit(values).await.unwrap() else {
            panic!("expected done");
        };
        assert_eq!(active.info().username, "Steve");
        assert!(flow.flow.is_none());
    }
}
