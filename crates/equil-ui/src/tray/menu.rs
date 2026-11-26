//! The tray menu as data (§6.8, I1–I3): what is listed and in which order.
//! The backends only turn these items into native menus.

use uuid::Uuid;

/// The words of the menu, in the UI language; fixed for the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuText {
    /// The disabled header above the running games.
    pub games_header: String,
    pub open: String,
    /// The disabled header of the account group.
    pub accounts: String,
    pub quit: String,
    /// "Quit" that asks first: it ends in an ellipsis.
    pub quit_ask: String,
    /// The state of an account that has a game running.
    pub playing: String,
    /// The state of an account whose saved session ended.
    pub needs_login: String,
}

/// One server with games running, with the players of those games.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLine {
    pub server: String,
    pub players: Vec<String>,
}

/// What an account row says besides its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    Idle,
    Playing,
    /// Its saved session ended. This wins over `Playing`: it is what the
    /// player has to act on.
    NeedsLogin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLine {
    pub uuid: Uuid,
    pub name: String,
    pub state: AccountState,
    /// The account in use. At most one line has it.
    pub current: bool,
}

/// Everything the menu is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuInput {
    pub text: MenuText,
    /// The servers with games running, in start order; empty without games.
    pub games: Vec<GameLine>,
    pub accounts: Vec<AccountLine>,
}

/// One row of the menu. The texts of `Open`, `AccountsHeader` and `Quit` are
/// in [`MenuText`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayItem {
    /// A disabled heading.
    Header(String),
    /// A disabled line of a running game: "Server: Steve, Alex".
    Game(String),
    Open,
    AccountsHeader,
    Account {
        uuid: Uuid,
        label: String,
        current: bool,
    },
    Separator,
    /// "Quit"; with `ask` it is "Quit…" and the launcher asks first (G9).
    Quit {
        ask: bool,
    },
}

/// The label of an account: its name and, if it matters, its state.
pub fn account_label(account: &AccountLine, text: &MenuText) -> String {
    match account.state {
        AccountState::Idle => account.name.clone(),
        AccountState::Playing => format!("{} ({})", account.name, text.playing),
        AccountState::NeedsLogin => format!("{} ({})", account.name, text.needs_login),
    }
}

/// The menu of I1 (no game) or I2 and I3 (games running).
pub fn menu(input: &MenuInput) -> Vec<TrayItem> {
    let mut items = Vec::new();
    if !input.games.is_empty() {
        items.push(TrayItem::Header(input.text.games_header.clone()));
        items.extend(
            input.games.iter().map(|game| {
                TrayItem::Game(format!("{}: {}", game.server, game.players.join(", ")))
            }),
        );
        items.push(TrayItem::Separator);
    }
    items.push(TrayItem::Open);
    if !input.accounts.is_empty() {
        items.push(TrayItem::Separator);
        items.push(TrayItem::AccountsHeader);
        items.extend(input.accounts.iter().map(|account| TrayItem::Account {
            uuid: account.uuid,
            label: account_label(account, &input.text),
            current: account.current,
        }));
    }
    items.push(TrayItem::Separator);
    items.push(TrayItem::Quit {
        ask: !input.games.is_empty(),
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> MenuText {
        MenuText {
            games_header: "Запущенные игры".to_owned(),
            open: "Открыть лаунчер".to_owned(),
            accounts: "Аккаунты".to_owned(),
            quit: "Выйти".to_owned(),
            quit_ask: "Выйти…".to_owned(),
            playing: "играет".to_owned(),
            needs_login: "нужен вход".to_owned(),
        }
    }

    fn account(n: u128, name: &str, state: AccountState, current: bool) -> AccountLine {
        AccountLine {
            uuid: Uuid::from_u128(n),
            name: name.to_owned(),
            state,
            current,
        }
    }

    fn game(server: &str, players: &[&str]) -> GameLine {
        GameLine {
            server: server.to_owned(),
            players: players.iter().map(|p| (*p).to_owned()).collect(),
        }
    }

    fn row(n: u128, label: &str, current: bool) -> TrayItem {
        TrayItem::Account {
            uuid: Uuid::from_u128(n),
            label: label.to_owned(),
            current,
        }
    }

    #[test]
    fn the_menu_without_games_is_open_accounts_quit() {
        let input = MenuInput {
            text: text(),
            games: Vec::new(),
            accounts: vec![
                account(1, "Steve", AccountState::Idle, true),
                account(2, "Alex", AccountState::Idle, false),
                account(3, "Nox", AccountState::NeedsLogin, false),
            ],
        };
        assert_eq!(
            menu(&input),
            [
                TrayItem::Open,
                TrayItem::Separator,
                TrayItem::AccountsHeader,
                row(1, "Steve", true),
                row(2, "Alex", false),
                row(3, "Nox (нужен вход)", false),
                TrayItem::Separator,
                TrayItem::Quit { ask: false },
            ]
        );
    }

    #[test]
    fn games_come_first_and_quit_asks() {
        let input = MenuInput {
            text: text(),
            games: vec![
                game("Выживание", &["Steve", "Alex"]),
                game("Индустриальный", &["Steve"]),
            ],
            accounts: vec![
                account(1, "Steve", AccountState::Playing, true),
                account(2, "Alex", AccountState::Playing, false),
                account(3, "Nox", AccountState::NeedsLogin, false),
            ],
        };
        assert_eq!(
            menu(&input),
            [
                TrayItem::Header("Запущенные игры".to_owned()),
                TrayItem::Game("Выживание: Steve, Alex".to_owned()),
                TrayItem::Game("Индустриальный: Steve".to_owned()),
                TrayItem::Separator,
                TrayItem::Open,
                TrayItem::Separator,
                TrayItem::AccountsHeader,
                row(1, "Steve (играет)", true),
                row(2, "Alex (играет)", false),
                row(3, "Nox (нужен вход)", false),
                TrayItem::Separator,
                TrayItem::Quit { ask: true },
            ]
        );
    }

    #[test]
    fn an_ended_session_wins_over_playing_in_the_label() {
        let both = account(1, "Nox", AccountState::NeedsLogin, false);
        assert_eq!(account_label(&both, &text()), "Nox (нужен вход)");
        let playing = account(2, "Steve", AccountState::Playing, false);
        assert_eq!(account_label(&playing, &text()), "Steve (играет)");
        let idle = account(3, "Alex", AccountState::Idle, false);
        assert_eq!(account_label(&idle, &text()), "Alex");
    }

    #[test]
    fn no_accounts_leave_out_the_group() {
        let input = MenuInput {
            text: text(),
            games: Vec::new(),
            accounts: Vec::new(),
        };
        assert_eq!(
            menu(&input),
            [
                TrayItem::Open,
                TrayItem::Separator,
                TrayItem::Quit { ask: false }
            ]
        );
    }

    #[test]
    fn at_most_one_account_is_checked() {
        let input = MenuInput {
            text: text(),
            games: Vec::new(),
            accounts: vec![
                account(1, "Steve", AccountState::Idle, false),
                account(2, "Alex", AccountState::Idle, true),
            ],
        };
        let checked = menu(&input)
            .iter()
            .filter(|item| matches!(item, TrayItem::Account { current: true, .. }))
            .count();
        assert_eq!(checked, 1);
    }
}
