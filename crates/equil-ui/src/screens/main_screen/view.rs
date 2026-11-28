//! What the main screen shows, as pure functions of the model's data: the tab
//! split of the server list, the heads of a server, the dimming rule and the
//! switches of the mod groups.

use std::collections::BTreeMap;

use equil_api::wire::ProfileInfo;
use equil_core::games::GameView;
use equil_core::instance::{ManifestView, PlayPhase};
use equil_core::sync::ModSelection;
use equil_format::manifest::Manifest;
use uuid::Uuid;

/// What is known of a server's manifest, for its mod groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModsView {
    /// The first fetch is running.
    Loading,
    /// The verified manifest, fresh or the last copy.
    Loaded(Box<ManifestView>),
    /// Nothing could be read, and there is no copy. The player sees a fixed
    /// message; the cause goes to the run log.
    Failed,
}

/// A tab of the server list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerTab {
    /// "Серверы": the ordinary servers.
    #[default]
    Servers,
    /// "Тестовые серверы".
    Test,
}

/// The tab a server is listed in.
pub fn tab_of(profile: &ProfileInfo) -> ServerTab {
    if profile.test {
        ServerTab::Test
    } else {
        ServerTab::Servers
    }
}

/// The tabs are shown only when the account sees at least one test server.
pub fn tabs_shown(profiles: &[ProfileInfo]) -> bool {
    profiles.iter().any(|profile| profile.test)
}

/// The tab that is really open: without test servers there is only one list.
pub fn effective_tab(profiles: &[ProfileInfo], tab: ServerTab) -> ServerTab {
    if tabs_shown(profiles) {
        tab
    } else {
        ServerTab::Servers
    }
}

/// The servers of `tab`, in the backend's order.
pub fn servers_of(profiles: &[ProfileInfo], tab: ServerTab) -> Vec<&ProfileInfo> {
    profiles
        .iter()
        .filter(|profile| tab_of(profile) == tab)
        .collect()
}

/// The tab to open once `selected` is the server shown: the selected server's
/// own, else the one that was open.
pub fn tab_for_selection(
    profiles: &[ProfileInfo],
    selected: Option<&str>,
    open: ServerTab,
) -> ServerTab {
    let own = selected
        .and_then(|id| profiles.iter().find(|profile| profile.id == id))
        .map(tab_of);
    effective_tab(profiles, own.unwrap_or(open))
}

/// What the content says of a server under maintenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Maintenance {
    /// The backend's own text, shown verbatim.
    Message(String),
    /// The fixed line of the launcher: no text, or an empty one.
    Default,
}

/// The maintenance note of `profile`, if it is under maintenance. The message
/// means nothing without the flag.
pub fn maintenance_of(profile: &ProfileInfo) -> Option<Maintenance> {
    if !profile.maintenance {
        return None;
    }
    Some(match profile.maintenance_message.as_deref() {
        None | Some("") => Maintenance::Default,
        Some(text) => Maintenance::Message(text.to_owned()),
    })
}

/// The accounts whose game of `profile_id` is running, each once, in the
/// order the games started.
pub fn players_of(games: &[GameView], profile_id: &str) -> Vec<Uuid> {
    let mut players: Vec<Uuid> = Vec::new();
    for game in games {
        let running = game.key.profile_id == profile_id
            && game.end.is_none()
            && game.phase == PlayPhase::Running;
        if running && !players.contains(&game.key.account) {
            players.push(game.key.account);
        }
    }
    players
}

/// Whether the server list is drawn dimmed (E2-E6): the current account's
/// game of the selected server is still being prepared, so it is not Running
/// yet. The cards stay clickable.
pub fn servers_dimmed(games: &[GameView], selected: Option<&str>, current: Option<Uuid>) -> bool {
    let (Some(selected), Some(current)) = (selected, current) else {
        return false;
    };
    games.iter().any(|game| {
        game.key.profile_id == selected
            && game.key.account == current
            && game.end.is_none()
            && game.phase != PlayPhase::Running
    })
}

/// Whether the files of `profile_id` are in use: a game of it is syncing or
/// running, for any account. The mod list is dimmed then and its switches do
/// nothing.
pub fn mods_locked(games: &[GameView], profile_id: &str) -> bool {
    games
        .iter()
        .any(|game| game.key.profile_id == profile_id && game.end.is_none())
}

/// One switch of the mod list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModRow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub on: bool,
}

/// The groups of `manifest` with the state each switch shows: the player's
/// choice, else the manifest's default.
pub fn mod_rows(manifest: &Manifest, choices: Option<&BTreeMap<String, bool>>) -> Vec<ModRow> {
    let empty = BTreeMap::new();
    let selection = ModSelection::resolve(manifest, choices.unwrap_or(&empty));
    manifest
        .mod_groups
        .iter()
        .map(|group| ModRow {
            id: group.id.clone(),
            name: group.name.clone(),
            description: group.description.clone(),
            on: selection.0.contains(&group.id),
        })
        .collect()
}

/// What the content shows under "Моды на выбор".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModsBody {
    /// No section at all: the manifest has no groups (D3).
    Hidden,
    /// Placeholders while the first fetch runs (D2).
    Loading,
    /// The error with "Повторить", only without a cached copy (D4).
    Failed,
    /// The grouped list of switches.
    Rows(Vec<ModRow>),
}

/// The mod section for what is known of the selected server's manifest.
pub fn mods_body(view: Option<&ModsView>, choices: Option<&BTreeMap<String, bool>>) -> ModsBody {
    match view {
        None | Some(ModsView::Loading) => ModsBody::Loading,
        Some(ModsView::Failed) => ModsBody::Failed,
        Some(ModsView::Loaded(loaded)) => {
            let rows = mod_rows(&loaded.manifest, choices);
            if rows.is_empty() {
                ModsBody::Hidden
            } else {
                ModsBody::Rows(rows)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use equil_core::download::Progress;
    use equil_core::games::{GameEnd, GameKey};
    use equil_format::manifest::{Launch, ModGroup};
    use equil_format::paths::ProfileId;

    use super::*;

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

    fn maintained(flag: bool, message: Option<&str>) -> ProfileInfo {
        ProfileInfo {
            maintenance: flag,
            maintenance_message: message.map(str::to_owned),
            ..profile("survival", false)
        }
    }

    #[test]
    fn without_the_flag_there_is_no_maintenance_even_with_a_message() {
        assert_eq!(maintenance_of(&maintained(false, None)), None);
        assert_eq!(maintenance_of(&maintained(false, Some("До 18:00"))), None);
    }

    #[test]
    fn maintenance_without_text_uses_the_default() {
        assert_eq!(
            maintenance_of(&maintained(true, None)),
            Some(Maintenance::Default)
        );
        assert_eq!(
            maintenance_of(&maintained(true, Some(""))),
            Some(Maintenance::Default)
        );
    }

    #[test]
    fn maintenance_with_text_shows_it() {
        assert_eq!(
            maintenance_of(&maintained(true, Some("До 18:00"))),
            Some(Maintenance::Message("До 18:00".to_owned()))
        );
    }

    fn mixed() -> Vec<ProfileInfo> {
        vec![
            profile("survival", false),
            profile("sandbox", true),
            profile("industrial", false),
            profile("event", true),
        ]
    }

    fn ids(list: Vec<&ProfileInfo>) -> Vec<&str> {
        list.into_iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn the_list_splits_into_the_two_tabs_in_the_backends_order() {
        let all = mixed();
        assert_eq!(
            ids(servers_of(&all, ServerTab::Servers)),
            ["survival", "industrial"]
        );
        assert_eq!(ids(servers_of(&all, ServerTab::Test)), ["sandbox", "event"]);
    }

    #[test]
    fn the_tabs_show_only_with_a_test_server() {
        assert!(tabs_shown(&mixed()));
        assert!(!tabs_shown(&[profile("survival", false)]));
        assert!(!tabs_shown(&[]));
    }

    #[test]
    fn without_test_servers_the_servers_tab_is_always_open() {
        let plain = [profile("survival", false)];
        assert_eq!(effective_tab(&plain, ServerTab::Test), ServerTab::Servers);
        assert_eq!(effective_tab(&mixed(), ServerTab::Test), ServerTab::Test);
    }

    #[test]
    fn the_tab_of_the_selected_server_is_open() {
        let all = mixed();
        let open = |selected, tab| tab_for_selection(&all, selected, tab);
        assert_eq!(open(Some("sandbox"), ServerTab::Servers), ServerTab::Test);
        assert_eq!(open(Some("survival"), ServerTab::Test), ServerTab::Servers);
        // Nothing selected, or a gone server: the open tab stays.
        assert_eq!(open(None, ServerTab::Test), ServerTab::Test);
        assert_eq!(open(Some("gone"), ServerTab::Test), ServerTab::Test);
    }

    #[test]
    fn a_stale_test_tab_closes_for_an_account_without_test_servers() {
        let plain = [profile("survival", false)];
        assert_eq!(
            tab_for_selection(&plain, Some("survival"), ServerTab::Test),
            ServerTab::Servers
        );
        assert_eq!(
            tab_for_selection(&[], None, ServerTab::Test),
            ServerTab::Servers
        );
    }

    fn game(profile: &str, account: Uuid, phase: PlayPhase, ended: bool) -> GameView {
        GameView {
            key: GameKey {
                profile_id: profile.to_owned(),
                account,
            },
            profile_name: profile.to_owned(),
            username: "name".to_owned(),
            phase,
            progress: Progress::default(),
            log: None,
            end: ended.then_some(GameEnd::Cancelled),
        }
    }

    #[test]
    fn only_running_games_show_a_head_and_each_account_once() {
        let (steve, alex, nox) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let games = [
            game("survival", steve, PlayPhase::Running, false),
            game("survival", alex, PlayPhase::Downloading, false),
            game("survival", nox, PlayPhase::Running, true),
            game("industrial", alex, PlayPhase::Running, false),
            game("survival", steve, PlayPhase::Running, false),
        ];
        assert_eq!(players_of(&games, "survival"), [steve]);
        assert_eq!(players_of(&games, "industrial"), [alex]);
        assert!(players_of(&games, "sandbox").is_empty());
    }

    #[test]
    fn the_list_dims_while_the_selected_server_syncs_for_the_current_account() {
        let (steve, alex) = (Uuid::from_u128(1), Uuid::from_u128(2));
        for (phase, dimmed) in [
            (PlayPhase::Preparing, true),
            (PlayPhase::WaitingForLock, true),
            (PlayPhase::Checking, true),
            (PlayPhase::Downloading, true),
            (PlayPhase::Starting, true),
            (PlayPhase::Running, false),
        ] {
            let games = [game("survival", steve, phase, false)];
            assert_eq!(
                servers_dimmed(&games, Some("survival"), Some(steve)),
                dimmed,
                "{phase:?}"
            );
            // Another account's game or another server does not dim it.
            assert!(!servers_dimmed(&games, Some("survival"), Some(alex)));
            assert!(!servers_dimmed(&games, Some("industrial"), Some(steve)));
        }
        let ended = [game("survival", steve, PlayPhase::Checking, true)];
        assert!(!servers_dimmed(&ended, Some("survival"), Some(steve)));
        let games = [game("survival", steve, PlayPhase::Checking, false)];
        assert!(!servers_dimmed(&games, None, Some(steve)));
        assert!(!servers_dimmed(&games, Some("survival"), None));
    }

    #[test]
    fn heads_keep_the_order_the_games_started_in() {
        let (steve, alex) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let games = [
            game("survival", alex, PlayPhase::Running, false),
            game("survival", steve, PlayPhase::Running, false),
        ];
        assert_eq!(players_of(&games, "survival"), [alex, steve]);
    }

    #[test]
    fn a_server_in_use_locks_its_mods_whatever_the_phase_or_the_account() {
        let account = Uuid::from_u128(1);
        for phase in [
            PlayPhase::Preparing,
            PlayPhase::WaitingForLock,
            PlayPhase::Checking,
            PlayPhase::Downloading,
            PlayPhase::Starting,
            PlayPhase::Running,
        ] {
            let games = [game("survival", account, phase, false)];
            assert!(mods_locked(&games, "survival"), "{phase:?}");
            assert!(!mods_locked(&games, "industrial"), "{phase:?}");
        }
    }

    #[test]
    fn a_finished_game_releases_the_mods() {
        let games = [game(
            "survival",
            Uuid::from_u128(1),
            PlayPhase::Running,
            true,
        )];
        assert!(!mods_locked(&games, "survival"));
        assert!(!mods_locked(&[], "survival"));
    }

    fn manifest() -> Manifest {
        let launch = Launch {
            main_class: "Main".to_owned(),
            classpath: Vec::new(),
            module_path: Vec::new(),
            jvm_args: Vec::new(),
            game_args: Vec::new(),
            natives_dir: None,
            working_dir: None,
            auth_jvm_arg: None,
            java: None,
            platforms: Vec::new(),
        };
        let mut manifest = Manifest::new(ProfileId::new("survival").unwrap(), 1, launch);
        let group = |id: &str, enabled| ModGroup {
            id: id.to_owned(),
            name: id.to_uppercase(),
            description: Some(format!("about {id}")),
            enabled,
        };
        manifest.mod_groups = vec![group("map", true), group("shaders", false)];
        manifest
    }

    fn states(rows: &[ModRow]) -> Vec<(&str, bool)> {
        rows.iter().map(|r| (r.id.as_str(), r.on)).collect()
    }

    #[test]
    fn the_switches_start_at_the_manifests_defaults() {
        let rows = mod_rows(&manifest(), None);
        assert_eq!(states(&rows), [("map", true), ("shaders", false)]);
        assert_eq!(rows[0].name, "MAP");
        assert_eq!(rows[0].description.as_deref(), Some("about map"));
    }

    #[test]
    fn a_choice_overrides_the_default_either_way() {
        let choices = BTreeMap::from([("map".to_owned(), false), ("shaders".to_owned(), true)]);
        let rows = mod_rows(&manifest(), Some(&choices));
        assert_eq!(states(&rows), [("map", false), ("shaders", true)]);
    }

    #[test]
    fn a_choice_for_an_unknown_group_is_ignored() {
        let choices = BTreeMap::from([("gone".to_owned(), true)]);
        let rows = mod_rows(&manifest(), Some(&choices));
        assert_eq!(states(&rows), [("map", true), ("shaders", false)]);
    }

    #[test]
    fn a_manifest_without_groups_has_no_rows() {
        let mut bare = manifest();
        bare.mod_groups.clear();
        assert!(mod_rows(&bare, None).is_empty());
    }

    #[test]
    fn an_unknown_or_loading_manifest_shows_placeholders() {
        assert_eq!(mods_body(None, None), ModsBody::Loading);
        assert_eq!(mods_body(Some(&ModsView::Loading), None), ModsBody::Loading);
    }

    #[test]
    fn a_failure_without_a_copy_shows_the_error() {
        let view = ModsView::Failed;
        assert_eq!(mods_body(Some(&view), None), ModsBody::Failed);
    }

    #[test]
    fn no_groups_no_section() {
        let mut bare = manifest();
        bare.mod_groups.clear();
        let view = ModsView::Loaded(Box::new(ManifestView {
            manifest: bare,
            offline: false,
        }));
        assert_eq!(mods_body(Some(&view), None), ModsBody::Hidden);
    }

    #[test]
    fn an_offline_copy_shows_its_groups_silently() {
        let view = ModsView::Loaded(Box::new(ManifestView {
            manifest: manifest(),
            offline: true,
        }));
        let ModsBody::Rows(rows) = mods_body(Some(&view), None) else {
            panic!("expected rows");
        };
        assert_eq!(rows.len(), 2);
    }
}
