//! What the action zone shows for the selected server and the current
//! account (§6.4): a pure function of the registry's games, so every row of
//! the table is a unit test.

use equil_core::games::GameView;
use equil_core::instance::PlayPhase;
use uuid::Uuid;

/// An account that plays the selected server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub account: Uuid,
    pub name: String,
}

/// The left side of the zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    None,
    /// E1: the prestarter's check is not over.
    CheckingUpdates,
    /// C1, E10: other accounts play this server; Play is still ready.
    Others(Vec<Player>),
    /// E8: the current account plays this server.
    AlreadyPlays(Player),
    /// E4.
    Downloading {
        done: u64,
        total: u64,
        bytes_per_sec: u64,
    },
    /// E5.
    WaitingForLock,
}

/// A phase without a byte count: a spinner and a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// E2: the file list.
    Preparing,
    /// E3.
    Checking,
    /// E5.
    Waiting,
    /// E6.
    Starting,
}

/// The Play button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayButton {
    Ready,
    /// E1: shown, but not clickable.
    Disabled,
    Busy(Busy),
    /// E4: the share of the bytes done, in whole percent.
    Progress {
        percent: u8,
    },
    /// E8: green "В игре", not clickable.
    Running,
}

/// The ghost button left of Play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    None,
    /// Q11: while the file list, the check and the download run.
    Cancel,
    /// While the current account plays this server.
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayView {
    pub status: Status,
    pub button: PlayButton,
    pub side: Side,
}

/// The whole-percent share of `done` in `total`; zero while the total is not
/// known, and never above 100.
pub fn percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let share = (u128::from(done) * 100 / u128::from(total)).min(100);
    u8::try_from(share).unwrap_or(100)
}

/// The zone for `current` and the games of the selected server that have not
/// ended. The current account's own game decides first, then the prestarter's
/// check, then the other players: only their Running games, as `players_of`
/// counts them.
///
/// `cancelling`: the player cancelled the current account's game and it has
/// not ended yet, so the zone is already back to Play. It counts only while
/// the core can still cancel the game's phase; once the game is Starting or
/// Running the cancel was lost and the zone shows the real state.
pub fn play_view(
    update_ready: bool,
    current: Option<Uuid>,
    games: &[&GameView],
    cancelling: bool,
) -> PlayView {
    let own = games
        .iter()
        .find(|game| Some(game.key.account) == current && game.end.is_none())
        .filter(|game| !(cancelling && cancellable(game.phase)));
    if let Some(game) = own {
        return own_game_view(game);
    }
    if !update_ready {
        return PlayView {
            status: Status::CheckingUpdates,
            button: PlayButton::Disabled,
            side: Side::None,
        };
    }
    let others: Vec<Player> = games
        .iter()
        .filter(|game| {
            Some(game.key.account) != current
                && game.end.is_none()
                && game.phase == PlayPhase::Running
        })
        .map(|game| player(game))
        .collect();
    PlayView {
        status: if others.is_empty() {
            Status::None
        } else {
            Status::Others(others)
        },
        button: PlayButton::Ready,
        side: Side::None,
    }
}

/// The phases in which `Games::cancel` stops the game.
fn cancellable(phase: PlayPhase) -> bool {
    matches!(
        phase,
        PlayPhase::Preparing
            | PlayPhase::WaitingForLock
            | PlayPhase::Checking
            | PlayPhase::Downloading
    )
}

fn player(game: &GameView) -> Player {
    Player {
        account: game.key.account,
        name: game.username.clone(),
    }
}

fn own_game_view(game: &GameView) -> PlayView {
    let busy = |busy| PlayView {
        status: Status::None,
        button: PlayButton::Busy(busy),
        side: Side::Cancel,
    };
    match game.phase {
        PlayPhase::Preparing => busy(Busy::Preparing),
        PlayPhase::Checking => busy(Busy::Checking),
        PlayPhase::Downloading => PlayView {
            status: Status::Downloading {
                done: game.progress.done_bytes,
                total: game.progress.total_bytes,
                bytes_per_sec: game.progress.bytes_per_sec,
            },
            button: PlayButton::Progress {
                percent: percent(game.progress.done_bytes, game.progress.total_bytes),
            },
            side: Side::Cancel,
        },
        // The zone offers no Cancel here, though the core would honour one.
        PlayPhase::WaitingForLock => PlayView {
            status: Status::WaitingForLock,
            button: PlayButton::Busy(Busy::Waiting),
            side: Side::None,
        },
        PlayPhase::Starting => PlayView {
            status: Status::None,
            button: PlayButton::Busy(Busy::Starting),
            side: Side::None,
        },
        PlayPhase::Running => PlayView {
            status: Status::AlreadyPlays(player(game)),
            button: PlayButton::Running,
            side: Side::Close,
        },
    }
}

/// Names for the status line: "A", "A и B", "A, B и C".
pub fn join_names(names: &[String], and: &str) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} {and} {last}", init.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use equil_core::download::Progress;
    use equil_core::games::{GameEnd, GameKey};

    use super::*;

    const STEVE: Uuid = Uuid::from_u128(1);
    const ALEX: Uuid = Uuid::from_u128(2);

    fn game(account: Uuid, name: &str, phase: PlayPhase) -> GameView {
        GameView {
            key: GameKey {
                profile_id: "survival".to_owned(),
                account,
            },
            profile_name: "Survival".to_owned(),
            username: name.to_owned(),
            phase,
            progress: Progress::default(),
            log: None,
            end: None,
        }
    }

    fn view(ready: bool, current: Uuid, games: &[GameView]) -> PlayView {
        let refs: Vec<&GameView> = games.iter().collect();
        play_view(ready, Some(current), &refs, false)
    }

    #[test]
    fn a_cancelled_game_shows_play_at_once() {
        let games = [game(STEVE, "Steve", PlayPhase::Downloading)];
        let refs: Vec<&GameView> = games.iter().collect();
        let v = play_view(true, Some(STEVE), &refs, true);
        assert_eq!(v.button, PlayButton::Ready);
        assert_eq!(v.status, Status::None);
        assert_eq!(v.side, Side::None);
        // Another account's game stays listed.
        let others = [
            game(STEVE, "Steve", PlayPhase::Downloading),
            game(ALEX, "Alex", PlayPhase::Running),
        ];
        let refs: Vec<&GameView> = others.iter().collect();
        let v = play_view(true, Some(STEVE), &refs, true);
        assert_eq!(v.button, PlayButton::Ready);
        assert!(matches!(v.status, Status::Others(_)));
    }

    #[test]
    fn a_lost_cancel_shows_the_real_state() {
        for (phase, button, side) in [
            (PlayPhase::Running, PlayButton::Running, Side::Close),
            (
                PlayPhase::Starting,
                PlayButton::Busy(Busy::Starting),
                Side::None,
            ),
        ] {
            let games = [game(STEVE, "Steve", phase)];
            let refs: Vec<&GameView> = games.iter().collect();
            let v = play_view(true, Some(STEVE), &refs, true);
            assert_eq!(v.button, button);
            assert_eq!(v.side, side);
        }
        let games = [game(STEVE, "Steve", PlayPhase::Running)];
        let refs: Vec<&GameView> = games.iter().collect();
        let v = play_view(true, Some(STEVE), &refs, true);
        assert!(matches!(v.status, Status::AlreadyPlays(_)));
    }

    #[test]
    fn nobody_plays_means_a_ready_button_and_no_status() {
        let v = view(true, STEVE, &[]);
        assert_eq!(v.status, Status::None);
        assert_eq!(v.button, PlayButton::Ready);
        assert_eq!(v.side, Side::None);
    }

    #[test]
    fn e1_waits_for_the_prestarter_with_a_disabled_button() {
        let v = view(false, STEVE, &[]);
        assert_eq!(v.status, Status::CheckingUpdates);
        assert_eq!(v.button, PlayButton::Disabled);
        assert_eq!(v.side, Side::None);
    }

    #[test]
    fn e2_and_e3_show_a_spinner_with_cancel() {
        for (phase, busy) in [
            (PlayPhase::Preparing, Busy::Preparing),
            (PlayPhase::Checking, Busy::Checking),
        ] {
            let v = view(true, STEVE, &[game(STEVE, "Steve", phase)]);
            assert_eq!(v.status, Status::None);
            assert_eq!(v.button, PlayButton::Busy(busy));
            assert_eq!(v.side, Side::Cancel);
        }
    }

    #[test]
    fn e4_shows_bytes_speed_and_the_percent_with_cancel() {
        let mut g = game(STEVE, "Steve", PlayPhase::Downloading);
        g.progress = Progress {
            total_bytes: 812,
            done_bytes: 301,
            bytes_per_sec: 12,
        };
        let v = view(true, STEVE, &[g]);
        assert_eq!(
            v.status,
            Status::Downloading {
                done: 301,
                total: 812,
                bytes_per_sec: 12
            }
        );
        assert_eq!(v.button, PlayButton::Progress { percent: 37 });
        assert_eq!(v.side, Side::Cancel);
    }

    #[test]
    fn e5_and_e6_have_no_cancel() {
        let v = view(
            true,
            STEVE,
            &[game(STEVE, "Steve", PlayPhase::WaitingForLock)],
        );
        assert_eq!(v.status, Status::WaitingForLock);
        assert_eq!(v.button, PlayButton::Busy(Busy::Waiting));
        assert_eq!(v.side, Side::None);
        let v = view(true, STEVE, &[game(STEVE, "Steve", PlayPhase::Starting)]);
        assert_eq!(v.status, Status::None);
        assert_eq!(v.button, PlayButton::Busy(Busy::Starting));
        assert_eq!(v.side, Side::None);
    }

    #[test]
    fn e8_shows_who_plays_with_close_and_a_green_button() {
        let v = view(true, STEVE, &[game(STEVE, "Steve", PlayPhase::Running)]);
        assert_eq!(
            v.status,
            Status::AlreadyPlays(Player {
                account: STEVE,
                name: "Steve".to_owned()
            })
        );
        assert_eq!(v.button, PlayButton::Running);
        assert_eq!(v.side, Side::Close);
    }

    #[test]
    fn e10_another_account_keeps_play_ready_and_the_switch_flips_the_view() {
        let games = [game(STEVE, "Steve", PlayPhase::Running)];
        let alex = view(true, ALEX, &games);
        assert_eq!(
            alex.status,
            Status::Others(vec![Player {
                account: STEVE,
                name: "Steve".to_owned()
            }])
        );
        assert_eq!(alex.button, PlayButton::Ready);
        assert_eq!(alex.side, Side::None);
        let steve = view(true, STEVE, &games);
        assert_eq!(steve.button, PlayButton::Running);
        assert_eq!(steve.side, Side::Close);
    }

    #[test]
    fn several_others_are_listed_in_start_order() {
        let games = [
            game(STEVE, "Steve", PlayPhase::Running),
            game(ALEX, "Alex", PlayPhase::Running),
        ];
        let v = view(true, Uuid::from_u128(3), &games);
        let Status::Others(others) = v.status else {
            panic!("others expected");
        };
        let names: Vec<&str> = others.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Steve", "Alex"]);
    }

    #[test]
    fn only_running_games_of_others_are_players() {
        for phase in [
            PlayPhase::Preparing,
            PlayPhase::WaitingForLock,
            PlayPhase::Checking,
            PlayPhase::Downloading,
            PlayPhase::Starting,
        ] {
            let v = view(true, ALEX, &[game(STEVE, "Steve", phase)]);
            assert_eq!(v.status, Status::None, "{phase:?}");
            assert_eq!(v.button, PlayButton::Ready, "{phase:?}");
        }
        let games = [
            game(STEVE, "Steve", PlayPhase::Downloading),
            game(Uuid::from_u128(3), "Nox", PlayPhase::Running),
        ];
        let Status::Others(others) = view(true, ALEX, &games).status else {
            panic!("others expected");
        };
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].name, "Nox");
    }

    #[test]
    fn a_game_in_progress_beats_the_update_wait() {
        let v = view(false, STEVE, &[game(STEVE, "Steve", PlayPhase::Checking)]);
        assert_eq!(v.button, PlayButton::Busy(Busy::Checking));
    }

    #[test]
    fn a_finished_game_does_not_count() {
        let mut g = game(STEVE, "Steve", PlayPhase::Running);
        g.end = Some(GameEnd::Cancelled);
        let v = view(true, STEVE, &[g]);
        assert_eq!(v.button, PlayButton::Ready);
        assert_eq!(v.status, Status::None);
    }

    #[test]
    fn the_percent_is_whole_and_capped() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(5, 0), 0);
        assert_eq!(percent(301, 812), 37);
        assert_eq!(percent(812, 812), 100);
        assert_eq!(percent(900, 812), 100);
        assert_eq!(percent(u64::MAX, u64::MAX), 100);
    }

    #[test]
    fn names_join_with_commas_and_the_word() {
        let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(join_names(&names(&[]), "и"), "");
        assert_eq!(join_names(&names(&["Steve"]), "и"), "Steve");
        assert_eq!(join_names(&names(&["Steve", "Alex"]), "и"), "Steve и Alex");
        assert_eq!(
            join_names(&names(&["Steve", "Alex", "Nox"]), "and"),
            "Steve, Alex and Nox"
        );
    }
}
