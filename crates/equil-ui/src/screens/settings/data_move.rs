//! The data folder move (F3-F6): pick a folder, confirm, move on the
//! background executor, then go on from the new place.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use equil_core::data_dir::{self, DataDirError, InstanceLock, Layout};
use futures::channel::oneshot::Canceled;
use gpui::{App, AppContext as _, Context, PathPromptOptions};

use crate::app::{CopySource, DialogSpec, LauncherModel};
use crate::components::{ButtonKind, DialogContent, NoteKind};
use crate::i18n::{Arg, t, t_args};
use crate::icon::IconName;

/// Where the data move stands.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MoveFlow {
    #[default]
    Idle,
    /// The files are moving; `dialog` is the place of F4 in the dialog stack.
    Moving { dialog: usize },
}

/// What the folder picker came back with.
#[derive(Debug, PartialEq, Eq)]
pub enum Picked {
    Folder(PathBuf),
    /// The player closed the picker.
    Nothing,
    /// The picker could not be opened.
    Failed(String),
}

/// The answer of `prompt_for_paths` as one thing.
pub fn picked(answer: Result<anyhow::Result<Option<Vec<PathBuf>>>, Canceled>) -> Picked {
    match answer {
        Ok(Ok(Some(paths))) => paths
            .into_iter()
            .next()
            .map_or(Picked::Nothing, Picked::Folder),
        Ok(Ok(None)) | Err(Canceled) => Picked::Nothing,
        Ok(Err(error)) => Picked::Failed(error.to_string()),
    }
}

/// Which dialog a failed move shows.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Another launcher holds the data directory (F5).
    OtherInstances,
    /// Anything else, with the technical text (F6).
    Stopped(String),
}

pub fn failure_of(error: &DataDirError) -> Failure {
    match error {
        DataDirError::OtherInstancesRunning => Failure::OtherInstances,
        other => Failure::Stopped(other.to_string()),
    }
}

fn path_text(path: &Path) -> String {
    path.display().to_string()
}

fn folder_icon() -> Option<(IconName, NoteKind)> {
    Some((IconName::Folder, NoteKind::Info))
}

/// F3.
fn confirm_spec(from: &Path, to: &Path, cx: &App, on_move: crate::app::ModelAction) -> DialogSpec {
    let from = Arg::from(path_text(from));
    let to = Arg::from(path_text(to));
    DialogSpec {
        content: DialogContent {
            icon: folder_icon(),
            title: t(cx, "settings-move-title"),
            body: vec![
                t(cx, "settings-move-body"),
                t_args(cx, "settings-move-from", &[("path", from)]),
                t_args(cx, "settings-move-to", &[("path", to)]),
            ],
            contacts: None,
            details: None,
            buttons: vec![
                (t(cx, "settings-cancel"), ButtonKind::Ghost),
                (t(cx, "settings-move"), ButtonKind::Primary),
            ],
        },
        copy: CopySource::None,
        actions: vec![None, Some(on_move)],
    }
}

/// F4: no button; it goes when the move ends.
fn moving_spec(cx: &App) -> DialogSpec {
    DialogSpec {
        content: DialogContent {
            icon: Some((IconName::Loader, NoteKind::Info)),
            title: t(cx, "settings-moving-title"),
            body: vec![t(cx, "settings-moving-body")],
            contacts: None,
            details: None,
            buttons: Vec::new(),
        },
        copy: CopySource::None,
        actions: Vec::new(),
    }
}

/// F5 and F6.
fn failure_spec(failure: Failure, cx: &App) -> DialogSpec {
    let (title, body, details, copy) = match failure {
        Failure::OtherInstances => (
            t(cx, "settings-busy-title"),
            t(cx, "settings-busy-body"),
            None,
            CopySource::None,
        ),
        Failure::Stopped(details) => (
            t(cx, "settings-failed-title"),
            t(cx, "settings-failed-body"),
            Some(details.into()),
            CopySource::RunLog,
        ),
    };
    DialogSpec {
        content: DialogContent {
            icon: Some((IconName::AlertCircle, NoteKind::Error)),
            title,
            body: vec![body],
            contacts: None,
            details,
            buttons: vec![(t(cx, "settings-understood"), ButtonKind::Ghost)],
        },
        copy,
        actions: vec![None],
    }
}

impl LauncherModel {
    /// Whether a game is on, which locks the data folder.
    pub fn game_running(&self) -> bool {
        self.games.iter().any(|game| game.end.is_none())
    }

    /// "Изменить…": asks for a folder, then for the player's word.
    pub fn choose_data_folder(&mut self, cx: &mut Context<Self>) {
        if self.game_running() || self.settings_ui.move_flow != MoveFlow::Idle {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let picked = picked(answer.await);
            this.update(cx, |model, cx| match picked {
                Picked::Folder(folder) => model.confirm_move(folder, cx),
                Picked::Nothing => {}
                Picked::Failed(error) => {
                    tracing::warn!("cannot open the folder picker: {error}");
                    let text = t(cx, "settings-pick-failed");
                    model.push_notice(NoteKind::Error, text, None, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// F3: nothing moves before the player agrees.
    pub fn confirm_move(&mut self, to: PathBuf, cx: &mut Context<Self>) {
        if to == self.layout.root() {
            return;
        }
        let on_move: crate::app::ModelAction = {
            let to = to.clone();
            Rc::new(move |model, cx| model.start_move(to.clone(), cx))
        };
        let spec = confirm_spec(self.layout.root(), &to, cx, on_move);
        self.show_dialog(spec, cx);
    }

    /// F4: moves the data to `to` off the UI thread, with this launcher's
    /// instance lock.
    pub fn start_move(&mut self, to: PathBuf, cx: &mut Context<Self>) {
        if self.game_running() || self.settings_ui.move_flow != MoveFlow::Idle {
            return;
        }
        let Some(lock) = self.instance_lock.take() else {
            return;
        };
        let spec = moving_spec(cx);
        self.show_dialog(spec, cx);
        self.settings_ui.move_flow = MoveFlow::Moving {
            dialog: self.dialogs.len() - 1,
        };
        let (default, from) = (self.default_root.clone(), self.layout.clone());
        cx.spawn(async move |this, cx| {
            let (lock, result) = cx
                .background_spawn(async move { move_off_thread(lock, &default, &from, &to) })
                .await;
            this.update(cx, |model, cx| model.finish_move(lock, result, cx))
                .ok();
        })
        .detach();
    }

    /// The move ended: the lock comes back, F4 goes, and the launcher either
    /// goes on from the new folder or says why it did not.
    fn finish_move(
        &mut self,
        lock: InstanceLock,
        result: Result<Layout, DataDirError>,
        cx: &mut Context<Self>,
    ) {
        self.instance_lock = Some(lock);
        if let MoveFlow::Moving { dialog } = self.settings_ui.move_flow
            && dialog < self.dialogs.len()
        {
            self.dialogs.remove(dialog);
        }
        self.settings_ui.move_flow = MoveFlow::Idle;
        match result {
            Ok(layout) => self.relocate(layout, cx),
            Err(error) => {
                tracing::warn!("the data move failed: {error}");
                let spec = failure_spec(failure_of(&error), cx);
                self.show_dialog(spec, cx);
            }
        }
        cx.notify();
    }
}

/// `move_data` with the lock handed back whatever happens.
fn move_off_thread(
    mut lock: InstanceLock,
    default: &Path,
    from: &Layout,
    to: &Path,
) -> (InstanceLock, Result<Layout, DataDirError>) {
    let result = data_dir::move_data(&mut lock, default, from, to);
    (lock, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_picked_folder_is_taken() {
        let answer = Ok(Ok(Some(vec![PathBuf::from("/a"), PathBuf::from("/b")])));
        assert_eq!(picked(answer), Picked::Folder(PathBuf::from("/a")));
    }

    #[test]
    fn a_closed_picker_picks_nothing() {
        assert_eq!(picked(Ok(Ok(None))), Picked::Nothing);
        assert_eq!(picked(Ok(Ok(Some(Vec::new())))), Picked::Nothing);
        assert_eq!(picked(Err(Canceled)), Picked::Nothing);
    }

    #[test]
    fn a_picker_that_cannot_open_is_a_failure() {
        let answer = Ok(Err(anyhow::anyhow!("no portal")));
        assert_eq!(picked(answer), Picked::Failed("no portal".to_owned()));
    }

    #[test]
    fn another_instance_is_f5_and_the_rest_is_f6_with_details() {
        assert_eq!(
            failure_of(&DataDirError::OtherInstancesRunning),
            Failure::OtherInstances
        );
        let full = DataDirError::TargetNotEmpty(PathBuf::from("/x"));
        assert_eq!(
            failure_of(&full),
            Failure::Stopped("the target directory /x is not empty".to_owned())
        );
    }

    #[test]
    fn moving_an_empty_data_folder_hands_the_lock_back_and_points_at_it() {
        let dir = tempfile_dir();
        let default = dir.join("default");
        let from = Layout::new(&default);
        let lock = InstanceLock::acquire(&default).unwrap();
        let to = dir.join("elsewhere");
        let (_lock, result) = move_off_thread(lock, &default, &from, &to);
        let layout = result.unwrap();
        assert_eq!(layout.root(), to);
        let resolved = data_dir::resolve(&default).unwrap();
        assert_eq!(resolved.root(), to);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tempfile_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "equil-ui-move-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
