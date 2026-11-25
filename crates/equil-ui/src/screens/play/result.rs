//! How a finished Play is told to the player (E9, G4-G8): the class of the
//! result and the dialog each class gets. Pure, so each class is a unit test.

use std::error::Error;

use equil_api::client::ClientError;
use equil_core::accounts::AccountsError;
use equil_core::download::DownloadError;
use equil_core::games::GameEnd;
use equil_core::instance::InstanceError;
use equil_core::launch::LaunchError;
use equil_core::sync::SyncError;

use crate::components::NoteKind;
use crate::icon::IconName;
use crate::screens::logs::exit_is_error;

/// What a result means to the player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultKind {
    /// A normal exit, a stop by the player or a cancel: nothing to say.
    Nothing,
    /// E9: the game closed with an error.
    ExitError,
    /// G5: the server's files changed during play.
    Tampered,
    /// G4: the manifest has no Java for this system.
    NoJava,
    /// G6: a signature, rollback or hash check failed.
    Untrusted,
    /// G7: the backend or the storage could not be reached.
    Download,
    /// G8: the Java runtime is used by another game.
    JavaBusy,
    /// The backend refused, with a message for the player.
    Backend(String),
    SessionExpired,
    /// The account no longer sees this server.
    ProfileUnavailable,
    /// The E8 status already says it.
    AlreadyPlaying,
    Generic,
}

/// The class of how a game ended.
pub fn result_kind(end: &GameEnd) -> ResultKind {
    match end {
        GameEnd::Cancelled => ResultKind::Nothing,
        GameEnd::Exited(exit) => {
            if exit.tampered.is_some() {
                ResultKind::Tampered
            } else if exit_is_error(exit.code, exit.stopped, false) {
                ResultKind::ExitError
            } else {
                ResultKind::Nothing
            }
        }
        GameEnd::Failed(error) => error_kind(error),
    }
}

fn error_kind(error: &InstanceError) -> ResultKind {
    match error {
        InstanceError::Cancelled => ResultKind::Nothing,
        InstanceError::AlreadyPlaying => ResultKind::AlreadyPlaying,
        InstanceError::ProfileUnavailable => ResultKind::ProfileUnavailable,
        InstanceError::Api(error) => client_kind(error),
        InstanceError::Accounts(AccountsError::SessionExpired) => ResultKind::SessionExpired,
        InstanceError::Accounts(AccountsError::Api(error)) => client_kind(error),
        InstanceError::Download(error) => download_kind(error),
        InstanceError::Sync(error) => sync_kind(error),
        InstanceError::NoJava { .. } | InstanceError::Launch(LaunchError::NoJava { .. }) => {
            ResultKind::NoJava
        }
        InstanceError::ProfileId(_)
        | InstanceError::Accounts(_)
        | InstanceError::Verify(_)
        | InstanceError::Lock(_)
        | InstanceError::Alt(_)
        | InstanceError::Game(_) => ResultKind::Generic,
    }
}

fn client_kind(error: &ClientError) -> ResultKind {
    match error {
        ClientError::Api { message, .. } => ResultKind::Backend(message.clone()),
        ClientError::Network(_) | ClientError::Status { .. } | ClientError::Decode(_) => {
            ResultKind::Download
        }
        ClientError::SpecMismatch { .. } | ClientError::Url(_) => ResultKind::Generic,
    }
}

fn download_kind(error: &DownloadError) -> ResultKind {
    match error {
        DownloadError::Failed { .. } | DownloadError::FetchFailed { .. } => ResultKind::Download,
        DownloadError::Cancelled => ResultKind::Nothing,
        DownloadError::NoStorage | DownloadError::BadStorage(_) | DownloadError::Client(_) => {
            ResultKind::Generic
        }
    }
}

fn sync_kind(error: &SyncError) -> ResultKind {
    match error {
        SyncError::Download(error) => download_kind(error),
        SyncError::Cancelled => ResultKind::Nothing,
        SyncError::Verify(_) | SyncError::Rollback { .. } => ResultKind::Untrusted,
        SyncError::RuntimeBusy { .. } => ResultKind::JavaBusy,
        SyncError::Format(_)
        | SyncError::WrongProfile { .. }
        | SyncError::State { .. }
        | SyncError::AssetMissing { .. }
        | SyncError::AssetIndex { .. }
        | SyncError::Lock(_)
        | SyncError::Io { .. } => ResultKind::Generic,
    }
}

/// The look of a Play error's dialog; its texts are `play-<key>-title` and
/// `play-<key>-body`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogShape {
    pub key: &'static str,
    pub icon: (IconName, NoteKind),
    /// The admin's contacts under the text.
    pub contacts: bool,
    /// The technical text under "Details".
    pub details: bool,
    /// "Закрыть" and a primary "Повторить" instead of "Понятно".
    pub retry: bool,
}

const ERROR: (IconName, NoteKind) = (IconName::AlertCircle, NoteKind::Error);
const WARNING: (IconName, NoteKind) = (IconName::AlertTriangle, NoteKind::Warning);

/// The dialog of a class, for those that get one.
pub fn dialog_shape(kind: &ResultKind) -> Option<DialogShape> {
    let shape = |key, icon, contacts, details, retry| {
        Some(DialogShape {
            key,
            icon,
            contacts,
            details,
            retry,
        })
    };
    match kind {
        ResultKind::NoJava => shape("no-java", WARNING, true, false, false),
        ResultKind::Tampered => shape("tamper", ERROR, false, true, false),
        ResultKind::Untrusted => shape("untrusted", ERROR, true, true, false),
        ResultKind::Download => shape("download", ERROR, false, true, true),
        ResultKind::JavaBusy => shape("java-busy", WARNING, false, false, false),
        ResultKind::ProfileUnavailable => shape("unavailable", WARNING, false, false, false),
        // The backend's message is the whole text.
        ResultKind::Backend(_) => shape("failed", ERROR, false, false, false),
        ResultKind::Generic => shape("failed", ERROR, false, true, false),
        ResultKind::Nothing
        | ResultKind::ExitError
        | ResultKind::SessionExpired
        | ResultKind::AlreadyPlaying => None,
    }
}

/// The error and what caused it, one per line.
pub fn error_chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let line = cause.to_string();
        if !text.contains(&line) {
            text.push_str("\ncaused by: ");
            text.push_str(&line);
        }
        source = cause.source();
    }
    text
}

/// The technical text of an ended game, for "Details" and the run log.
pub fn end_details(end: &GameEnd) -> String {
    match end {
        GameEnd::Failed(error) => error_chain(error.as_ref()),
        GameEnd::Exited(exit) => match &exit.tampered {
            Some(path) => format!("changed during play: {}", path.display()),
            None => match exit.code {
                Some(code) => format!("the game exited with code {code}"),
                None => "the game was killed by a signal".to_owned(),
            },
        },
        GameEnd::Cancelled => "cancelled".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use equil_core::game::GameExit;
    use equil_core::sync::SyncError;
    use equil_format::contacts::Contacts;
    use equil_format::paths::RelPath;
    use equil_format::platform::Platform;
    use equil_format::signed_ref::VerifyError;

    use super::*;

    fn exit(code: Option<i32>, stopped: bool, tampered: Option<&str>) -> GameEnd {
        GameEnd::Exited(GameExit {
            code,
            tampered: tampered.map(PathBuf::from),
            stopped,
            session_ok: true,
        })
    }

    fn failed(error: InstanceError) -> GameEnd {
        GameEnd::Failed(Arc::new(error))
    }

    fn api(message: &str) -> ClientError {
        ClientError::Api {
            status: 403,
            code: "forbidden".to_owned(),
            message: message.to_owned(),
        }
    }

    #[test]
    fn a_clean_stop_or_cancel_says_nothing() {
        assert_eq!(
            result_kind(&exit(Some(0), false, None)),
            ResultKind::Nothing
        );
        assert_eq!(result_kind(&exit(Some(1), true, None)), ResultKind::Nothing);
        assert_eq!(result_kind(&exit(None, true, None)), ResultKind::Nothing);
        assert_eq!(result_kind(&GameEnd::Cancelled), ResultKind::Nothing);
    }

    #[test]
    fn a_failed_exit_is_e9_and_a_tamper_is_g5() {
        assert_eq!(
            result_kind(&exit(Some(1), false, None)),
            ResultKind::ExitError
        );
        assert_eq!(result_kind(&exit(None, false, None)), ResultKind::ExitError);
        assert_eq!(
            result_kind(&exit(None, true, Some("mods/a.jar"))),
            ResultKind::Tampered
        );
    }

    #[test]
    fn no_java_is_g4_whichever_layer_found_it() {
        let platform = Platform::current().unwrap_or(Platform::ALL[0]);
        let top = InstanceError::NoJava {
            platform,
            contacts: Contacts::default(),
        };
        assert_eq!(result_kind(&failed(top)), ResultKind::NoJava);
        let launch = InstanceError::Launch(LaunchError::NoJava { platform });
        assert_eq!(result_kind(&failed(launch)), ResultKind::NoJava);
    }

    #[test]
    fn signature_rollback_and_hash_errors_are_g6() {
        let rollback = SyncError::Rollback { seen: 5, got: 3 };
        assert_eq!(
            result_kind(&failed(InstanceError::Sync(rollback))),
            ResultKind::Untrusted
        );
        let hash = SyncError::Verify(VerifyError::HashMismatch);
        assert_eq!(
            result_kind(&failed(InstanceError::Sync(hash))),
            ResultKind::Untrusted
        );
    }

    #[test]
    fn download_and_fetch_failures_are_g7() {
        let fetch = DownloadError::FetchFailed {
            url: "https://example.org/x".to_owned(),
            reason: "reset".to_owned(),
        };
        assert_eq!(
            result_kind(&failed(InstanceError::Download(fetch))),
            ResultKind::Download
        );
        let status = InstanceError::Api(ClientError::Status { status: 503 });
        assert_eq!(result_kind(&failed(status)), ResultKind::Download);
        let sync = SyncError::Download(DownloadError::NoStorage);
        assert_eq!(
            result_kind(&failed(InstanceError::Sync(sync))),
            ResultKind::Generic
        );
    }

    #[test]
    fn a_busy_runtime_is_g8() {
        let Ok(dir) = RelPath::new("java/17") else {
            panic!("a valid path");
        };
        let busy = SyncError::RuntimeBusy { dir };
        assert_eq!(
            result_kind(&failed(InstanceError::Sync(busy))),
            ResultKind::JavaBusy
        );
    }

    #[test]
    fn the_backends_message_is_kept_verbatim() {
        let error = InstanceError::Api(api("Вы заблокированы"));
        assert_eq!(
            result_kind(&failed(error)),
            ResultKind::Backend("Вы заблокированы".to_owned())
        );
        let through_accounts = InstanceError::Accounts(AccountsError::Api(api("Нельзя")));
        assert_eq!(
            result_kind(&failed(through_accounts)),
            ResultKind::Backend("Нельзя".to_owned())
        );
    }

    #[test]
    fn session_profile_and_already_playing_have_their_own_classes() {
        let expired = InstanceError::Accounts(AccountsError::SessionExpired);
        assert_eq!(result_kind(&failed(expired)), ResultKind::SessionExpired);
        assert_eq!(
            result_kind(&failed(InstanceError::ProfileUnavailable)),
            ResultKind::ProfileUnavailable
        );
        assert_eq!(
            result_kind(&failed(InstanceError::AlreadyPlaying)),
            ResultKind::AlreadyPlaying
        );
        assert_eq!(
            result_kind(&failed(InstanceError::Cancelled)),
            ResultKind::Nothing
        );
    }

    #[test]
    fn other_errors_are_generic() {
        let corrupt = InstanceError::Accounts(AccountsError::Corrupt("bad".to_owned()));
        assert_eq!(result_kind(&failed(corrupt)), ResultKind::Generic);
        let spec = InstanceError::Api(ClientError::SpecMismatch {
            backend: 2,
            launcher: 1,
        });
        assert_eq!(result_kind(&failed(spec)), ResultKind::Generic);
    }

    #[test]
    fn only_the_play_errors_get_a_dialog() {
        for kind in [
            ResultKind::Nothing,
            ResultKind::ExitError,
            ResultKind::SessionExpired,
            ResultKind::AlreadyPlaying,
        ] {
            assert_eq!(dialog_shape(&kind), None, "{kind:?}");
        }
        let no_java = dialog_shape(&ResultKind::NoJava);
        assert!(no_java.is_some_and(|s| s.contacts && !s.retry));
        let untrusted = dialog_shape(&ResultKind::Untrusted);
        assert!(untrusted.is_some_and(|s| s.contacts && s.details));
        let download = dialog_shape(&ResultKind::Download);
        assert!(download.is_some_and(|s| s.retry && s.details));
        let busy = dialog_shape(&ResultKind::JavaBusy);
        assert!(busy.is_some_and(|s| !s.details && !s.retry));
    }

    #[test]
    fn details_carry_the_error_and_its_causes() {
        let end = failed(InstanceError::Api(ClientError::Status { status: 503 }));
        assert!(end_details(&end).contains("503"));
        let tamper = exit(None, false, Some("mods/a.jar"));
        assert!(end_details(&tamper).contains("mods/a.jar"));
        assert!(end_details(&exit(Some(3), false, None)).contains("code 3"));
    }
}
