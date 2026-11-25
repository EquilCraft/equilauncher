//! The account chip in the top bar and the switcher popover (C1-C3).
//!
//! The rows, the click targets and the removal order are pure functions over
//! the model's data; the render functions only draw them.

use std::cell::Cell;
use std::rc::Rc;

use equil_core::config::CoreConfig;
use equil_core::games::GameView;
use gpui::{
    Anchor, AnyElement, App, Bounds, BoxShadow, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled, Window, anchored, black, canvas, deferred, div, point,
    px, rgb,
};
use gpui_tokio::Tokio;
use uuid::Uuid;

use crate::app::{AccountRow, LauncherModel, LoginReason, Mode, Overlay, Route};
use crate::components::{Button, ButtonKind, HeadSource, NoteKind, head};
use crate::i18n::{Arg, t as tr, t_args};
use crate::icon::{IconName, icon};
use crate::text::selection::{ClearSelection, SelectionArea, selectable};
use crate::theme::{Theme, TypeStyle, size, theme};

/// The green of "playing" and the red of "needs a login" in the state lines.
const PLAYING_TEXT: u32 = 0x00b9_e7a3;
const RELOGIN_TEXT: u32 = 0x00ff_9a9c;
/// The text of a disabled row.
const FAINT: u32 = 0x005e_5a54;

/// What the switcher needs between frames.
#[derive(Default)]
pub struct AccountsState {
    /// The account whose removal is being asked for (C3).
    pub confirm_remove: Option<Uuid>,
    area: Option<Entity<SelectionArea>>,
    /// Held by the popover so that Esc reaches it.
    focus: Option<FocusHandle>,
    /// Where the chip was last painted; the popover hangs under it.
    chip_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl AccountsState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }
}

/// A game that is still on, as the switcher needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayingGame {
    pub account: Uuid,
    /// The server's name as the backend lists it.
    pub server: String,
}

/// The games that have not ended, in the registry's order.
pub fn playing_games(games: &[GameView]) -> Vec<PlayingGame> {
    games
        .iter()
        .filter(|game| game.end.is_none())
        .map(|game| PlayingGame {
            account: game.key.account,
            server: game.profile_name.clone(),
        })
        .collect()
}

/// The state line of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowState {
    Idle,
    /// The names of the servers the account plays.
    Playing(Vec<String>),
    /// The saved session ended. It wins over `Playing`: a click can only log
    /// in, and the red line is the one to act on.
    NeedsLogin,
}

/// One row of the popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRowView {
    pub uuid: Uuid,
    pub name: String,
    pub state: RowState,
    pub current: bool,
    /// An account in a game is never removed.
    pub can_remove: bool,
    /// The removal is being asked for: the row shows the question instead.
    pub confirming: bool,
}

/// The rows, in the order the accounts were added.
pub fn rows(
    accounts: &[AccountRow],
    current: Option<Uuid>,
    playing: &[PlayingGame],
    confirm_remove: Option<Uuid>,
) -> Vec<AccountRowView> {
    accounts
        .iter()
        .map(|row| {
            let uuid = row.info.uuid;
            let servers: Vec<String> = playing
                .iter()
                .filter(|game| game.account == uuid)
                .map(|game| game.server.clone())
                .collect();
            let can_remove = servers.is_empty();
            let state = if row.needs_login {
                RowState::NeedsLogin
            } else if can_remove {
                RowState::Idle
            } else {
                RowState::Playing(servers)
            };
            AccountRowView {
                uuid,
                name: row.info.username.clone(),
                state,
                current: current == Some(uuid),
                can_remove,
                confirming: can_remove && confirm_remove == Some(uuid),
            }
        })
        .collect()
}

/// What a click on a row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowClick {
    /// The account is in use already: only close the popover.
    Close,
    Switch(Uuid),
    Login(Uuid),
}

pub fn row_click(row: &AccountRowView) -> RowClick {
    if row.state == RowState::NeedsLogin {
        RowClick::Login(row.uuid)
    } else if row.current {
        RowClick::Close
    } else {
        RowClick::Switch(row.uuid)
    }
}

/// Whether no more accounts can be added.
pub fn at_limit(count: usize, max: usize) -> bool {
    count >= max
}

/// The servers of a state line: `«A», «B»`.
pub fn servers_arg(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("«{name}»"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where the player goes after the account `removed` is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterRemoval {
    /// Another account with a live session takes over.
    Switch(Uuid),
    /// Only accounts that need a login are left: log in to the first.
    Login(Uuid),
    /// No account is left.
    NoAccount,
}

/// The next account: the one after the removed in the list, wrapping round;
/// the ones whose session ended come last.
pub fn after_removal(accounts: &[AccountRow], removed: Uuid) -> AfterRemoval {
    let at = accounts
        .iter()
        .position(|row| row.info.uuid == removed)
        .unwrap_or(0);
    let others: Vec<&AccountRow> = accounts[at..]
        .iter()
        .skip(1)
        .chain(accounts[..at].iter())
        .collect();
    if let Some(row) = others.iter().find(|row| !row.needs_login) {
        AfterRemoval::Switch(row.info.uuid)
    } else if let Some(row) = others.first() {
        AfterRemoval::Login(row.info.uuid)
    } else {
        AfterRemoval::NoAccount
    }
}

impl LauncherModel {
    /// How many accounts the launcher keeps.
    pub fn max_accounts(&self) -> usize {
        match &self.config.mode {
            Mode::Project(config) => config.max_accounts,
            // The demo's core config is the default one.
            Mode::Demo => CoreConfig::DEFAULT_MAX_ACCOUNTS,
        }
    }

    /// The rows of the popover right now.
    pub fn account_rows(&self) -> Vec<AccountRowView> {
        let current = self.current.as_ref().map(|account| account.info().uuid);
        rows(
            &self.accounts,
            current,
            &playing_games(&self.games),
            self.accounts_ui.confirm_remove,
        )
    }

    /// A row was clicked.
    pub fn pick_account(&mut self, click: RowClick, cx: &mut Context<Self>) {
        match click {
            RowClick::Close => self.set_overlay(None, cx),
            RowClick::Switch(uuid) => {
                self.set_overlay(None, cx);
                self.switch_account(uuid, cx);
            }
            RowClick::Login(uuid) => {
                self.set_route(Route::Login(LoginReason::SessionEnded(uuid)), cx);
            }
        }
    }

    /// Opens the popover, or closes it when it is open.
    pub fn toggle_accounts(&mut self, cx: &mut Context<Self>) -> Option<FocusHandle> {
        if self.overlay == Some(Overlay::Accounts) {
            self.set_overlay(None, cx);
            return None;
        }
        self.accounts_ui.confirm_remove = None;
        let focus = self
            .accounts_ui
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        self.set_overlay(Some(Overlay::Accounts), cx);
        Some(focus)
    }

    /// Logs the account out and forgets it. An account in a game stays. When
    /// it was the one in use, the next one takes over, or the login opens.
    pub fn remove_account(&mut self, uuid: Uuid, cx: &mut Context<Self>) {
        self.accounts_ui.confirm_remove = None;
        cx.notify();
        let playing = playing_games(&self.games);
        if playing.iter().any(|game| game.account == uuid) {
            return;
        }
        let Some(core) = &self.core else {
            return;
        };
        let accounts = core.accounts.clone();
        let task = Tokio::spawn(cx, async move { accounts.remove(uuid).await });
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(result) => result,
                Err(error) => Err(equil_core::accounts::AccountsError::Io(
                    std::io::Error::other(error),
                )),
            };
            this.update(cx, |model, cx| match result {
                Ok(()) => model.account_removed(uuid, cx),
                Err(error) => {
                    model.reload_accounts(cx);
                    model.push_notice(NoteKind::Error, error.to_string(), None, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The core has forgotten `uuid`: update the list and, if it was in use,
    /// move on.
    fn account_removed(&mut self, uuid: Uuid, cx: &mut Context<Self>) {
        let was_current = self
            .current
            .as_ref()
            .is_some_and(|account| account.info().uuid == uuid);
        let next = after_removal(&self.accounts, uuid);
        self.reload_accounts(cx);
        if !was_current {
            return;
        }
        // The removed account must not play any more.
        self.current = None;
        match next {
            AfterRemoval::Switch(next) => self.switch_account(next, cx),
            AfterRemoval::Login(next) => {
                self.forget_remembered_account(cx);
                self.set_route(Route::Login(LoginReason::SessionEnded(next)), cx);
            }
            AfterRemoval::NoAccount => {
                self.forget_remembered_account(cx);
                self.profiles.clear();
                self.selected = None;
                self.set_route(Route::Login(LoginReason::NoAccount), cx);
            }
        }
    }

    fn forget_remembered_account(&mut self, cx: &mut Context<Self>) {
        self.update_settings(|settings| settings.account = None, cx);
    }
}

/// The chip in the top bar: the head, the name and a chevron. A click opens
/// the popover.
pub fn account_chip(
    model: &Entity<LauncherModel>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *theme(cx);
    let (uuid, name, open, bounds) = {
        let state = model.read(cx);
        let Some(current) = &state.current else {
            return div().into_any_element();
        };
        let info = current.info();
        (
            info.uuid,
            SharedString::from(info.username.clone()),
            state.overlay == Some(Overlay::Accounts),
            Rc::clone(&state.accounts_ui.chip_bounds),
        )
    };
    let source = model.update(cx, |model, cx| {
        model.head(uuid, head_px(size::HEAD_MD), window, cx)
    });
    let on_click = {
        let model = model.clone();
        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            let focus = model.update(cx, |model, cx| model.toggle_accounts(cx));
            if let Some(focus) = focus {
                window.focus(&focus, cx);
            }
        }
    };
    let mut chip = div()
        .id("account-chip")
        .relative()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(size::TITLE_BAR_BUTTON)
        .pl(px(2.0))
        .pr(px(8.0))
        .rounded(size::RADIUS_SM)
        .border_1()
        .text_color(t.text)
        .text_size(px(12.5))
        .line_height(px(16.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer();
    chip = if open {
        chip.border_color(t.gold_tint_35).bg(t.gold_tint_7)
    } else {
        chip.border_color(t.line)
            .hover(move |style| style.bg(t.raised))
    };
    chip.child(head(source, size::HEAD_MD, None))
        .child(name)
        .child(
            icon(IconName::ChevronDown)
                .size(size::ICON_SM)
                .text_color(t.muted),
        )
        .child(
            canvas(
                move |chip_bounds, _, _| bounds.set(Some(chip_bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .on_click(on_click)
        .into_any_element()
}

/// The side of a head in logical pixels, for the head cache.
fn head_px(size: Pixels) -> u32 {
    // A small positive size; the cast saturates.
    f32::from(size).round() as u32
}

/// The popover under the chip, right edges aligned, for
/// [`Overlay::Accounts`](crate::app::Overlay::Accounts). It closes on Esc;
/// the click outside is the shell's.
pub fn render_popover(
    model: &Entity<LauncherModel>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *theme(cx);
    let (area, focus) = model.update(cx, |model, cx| {
        let state = &mut model.accounts_ui;
        let area = state
            .area
            .get_or_insert_with(|| SelectionArea::new(cx))
            .clone();
        let focus = state.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        (area, focus)
    });
    let (views, max, chip_bounds) = {
        let state = model.read(cx);
        (
            state.account_rows(),
            state.max_accounts(),
            state.accounts_ui.chip_bounds.get(),
        )
    };
    let count = views.len();
    let full = at_limit(count, max);

    let mut list = div().flex().flex_col();
    for (index, view) in views.into_iter().enumerate() {
        let source = model.update(cx, |model, cx| {
            model.head(view.uuid, head_px(size::HEAD_LG), window, cx)
        });
        list = list.child(if view.confirming {
            confirm_block(model, &area, &view, &t, cx)
        } else {
            account_row(model, index, &view, source, &t, cx)
        });
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(28.0))
        .px(size::GRID)
        .text_secondary()
        .text_color(t.muted)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(selectable(&area, 0, tr(cx, "accounts-title"))),
        )
        .child(div().tnum().child(selectable(
            &area,
            1,
            t_args(
                cx,
                "accounts-count",
                &[
                    ("n", Arg::Num(to_i64(count))),
                    ("max", Arg::Num(to_i64(max))),
                ],
            ),
        )));

    let popover = div()
        .id("accounts-popover")
        .track_focus(&focus)
        .on_action({
            let model = model.clone();
            move |_: &ClearSelection, _, cx| {
                model.update(cx, |model, cx| model.set_overlay(None, cx));
            }
        })
        .occlude()
        .flex()
        .flex_col()
        .w(size::POPOVER_W)
        .p(size::GRID_TIGHT)
        .rounded(size::RADIUS_LG)
        .border_1()
        .border_color(t.line_strong)
        .bg(t.surface_2)
        .text_color(t.text)
        .text_body()
        .shadow(vec![BoxShadow {
            color: black().alpha(0.7),
            offset: point(px(0.0), px(14.0)),
            blur_radius: px(40.0),
            spread_radius: px(0.0),
            inset: false,
        }])
        .child(header)
        .child(list)
        .child(
            div()
                .h(px(1.0))
                .mx(size::GRID_TIGHT)
                .my(size::GRID_TIGHT)
                .bg(t.line),
        )
        .child(add_row(model, &area, full, max, &t, cx));

    let place = anchored()
        .anchor(Anchor::TopRight)
        .offset(point(px(0.0), size::GRID_TIGHT))
        .snap_to_window_with_margin(size::GRID);
    let place = match chip_bounds {
        Some(bounds) => place.attach(bounds, Anchor::BottomRight),
        // Before the chip was painted: where it sits in the top bar.
        None => place.position(point(window.viewport_size().width - px(188.0), px(34.0))),
    };
    deferred(place.child(popover)).into_any_element()
}

fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// One account: its head, name and state; a check on the current one, a remove
/// button on hover.
fn account_row(
    model: &Entity<LauncherModel>,
    index: usize,
    view: &AccountRowView,
    source: HeadSource,
    t: &Theme,
    cx: &mut App,
) -> AnyElement {
    let group = SharedString::from(format!("account-row-{index}"));
    let state_line = match &view.state {
        RowState::Idle => None,
        RowState::Playing(servers) => {
            let text = t_args(
                cx,
                "accounts-playing",
                &[
                    ("count", Arg::Num(to_i64(servers.len()))),
                    ("servers", Arg::from(servers_arg(servers))),
                ],
            );
            Some(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_color(rgb(PLAYING_TEXT))
                    .child(playing_dot(t))
                    .child(div().truncate().child(text)),
            )
        }
        RowState::NeedsLogin => Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .text_color(rgb(RELOGIN_TEXT))
                .child(div().truncate().child(tr(cx, "accounts-needs-login"))),
        ),
    };
    let name_color = if view.current { t.gold_text } else { t.text };
    let pick = {
        let model = model.clone();
        let click = row_click(view);
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| model.pick_account(click, cx));
        }
    };
    let main = div()
        .id(("account-pick", index))
        .flex()
        .flex_row()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(px(10.0))
        .cursor_pointer()
        .on_click(pick)
        .child(head(source, size::HEAD_LG, None))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(name_color)
                        .child(SharedString::from(view.name.clone())),
                )
                .children(state_line.map(|line| line.text_small())),
        );

    let mut slot = div().relative().flex_none().size(px(24.0));
    if view.current {
        let mut check = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.gold)
            .child(icon(IconName::Check).size(size::ICON));
        if view.can_remove {
            let group = group.clone();
            check = check.group_hover(group, |style| style.invisible());
        }
        slot = slot.child(check);
    }
    if view.can_remove {
        let uuid = view.uuid;
        let ask = {
            let model = model.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                model.update(cx, |model, cx| {
                    model.accounts_ui.confirm_remove = Some(uuid);
                    cx.notify();
                });
            }
        };
        let red = t.red;
        slot = slot.child(
            div()
                .id(("account-remove", index))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(size::RADIUS_SM)
                .bg(red.alpha(0.08))
                .text_color(red)
                .cursor_pointer()
                .invisible()
                .group_hover(group.clone(), |style| style.visible())
                .on_click(ask)
                .child(icon(IconName::Trash).size(size::ICON_SM)),
        );
    }

    let mut row = div()
        .id(("account-row", index))
        .group(group)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(size::POPOVER_ROW_H)
        .px(size::GRID)
        .rounded(size::RADIUS_MD);
    row = if view.current {
        row.bg(t.gold_tint_7)
    } else {
        let raised = t.raised;
        row.hover(move |style| style.bg(raised))
    };
    row.child(main).child(slot).into_any_element()
}

/// The glowing dot before "playing".
fn playing_dot(t: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(5.0))
        .rounded_full()
        .bg(t.green)
        .shadow(vec![BoxShadow {
            color: t.green.alpha(0.8),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(6.0),
            spread_radius: px(0.0),
            inset: false,
        }])
}

/// The removal question that takes the place of the row (C3).
fn confirm_block(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    view: &AccountRowView,
    t: &Theme,
    cx: &mut App,
) -> AnyElement {
    let uuid = view.uuid;
    let question = t_args(
        cx,
        "accounts-remove-confirm",
        &[("name", Arg::from(view.name.as_str()))],
    );
    let cancel = {
        let model = model.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| {
                model.accounts_ui.confirm_remove = None;
                cx.notify();
            });
        }
    };
    let remove = {
        let model = model.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| model.remove_account(uuid, cx));
        }
    };
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .my(px(2.0))
        .px(size::GRID)
        .py(px(10.0))
        .rounded(size::RADIUS_MD)
        .border_1()
        .border_color(t.red.alpha(0.40))
        .bg(t.red.alpha(0.08))
        .text_size(px(12.5))
        .line_height(px(18.0))
        .child(selectable(area, 2, question))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "account-remove-cancel",
                        tr(cx, "accounts-cancel"),
                        ButtonKind::Ghost,
                    )
                    .small()
                    .on_click(cancel),
                )
                .child(
                    Button::new(
                        "account-remove-confirm",
                        tr(cx, "accounts-remove"),
                        ButtonKind::Danger,
                    )
                    .small()
                    .on_click(remove),
                ),
        )
        .into_any_element()
}

/// "Add account" with the dashed plus tile; at the limit it is disabled and
/// says why.
fn add_row(
    model: &Entity<LauncherModel>,
    area: &Entity<SelectionArea>,
    full: bool,
    max: usize,
    t: &Theme,
    cx: &mut App,
) -> AnyElement {
    let label = tr(cx, "accounts-add");
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(5.0))
        .border_1()
        .border_dashed()
        .border_color(t.line_strong)
        .text_color(t.muted)
        .child(icon(IconName::Plus).size(size::ICON_SM));
    let mut row = div()
        .id("account-add")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(38.0))
        .px(size::GRID)
        .rounded(size::RADIUS_MD)
        .font_weight(FontWeight::MEDIUM)
        .child(tile)
        .child(label);
    if full {
        row = row
            .text_color(rgb(FAINT))
            .cursor(gpui::CursorStyle::OperationNotAllowed);
    } else {
        let raised = t.raised;
        let open = {
            let model = model.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                model.update(cx, |model, cx| {
                    model.set_overlay(Some(Overlay::AddAccount), cx);
                });
            }
        };
        row = row
            .cursor_pointer()
            .hover(move |style| style.bg(raised))
            .on_click(open);
    }
    let mut block = div().flex().flex_col().child(row);
    if full {
        let text = t_args(cx, "accounts-limit", &[("max", Arg::Num(to_i64(max)))]);
        block = block.child(
            div()
                .pl(px(42.0))
                .pr(size::GRID)
                .pb(px(6.0))
                .text_small()
                .text_color(t.muted)
                .child(selectable(area, 3, text)),
        );
    }
    block.into_any_element()
}

#[cfg(test)]
mod tests {
    use equil_core::accounts::AccountInfo;

    use super::*;
    use crate::i18n::{Lang, Localizer};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn account(n: u128, name: &str, needs_login: bool) -> AccountRow {
        AccountRow {
            info: AccountInfo {
                uuid: id(n),
                username: name.to_owned(),
                skin_url: None,
            },
            needs_login,
        }
    }

    fn three() -> Vec<AccountRow> {
        vec![
            account(1, "Steve", false),
            account(2, "Alex", false),
            account(3, "Nox", true),
        ]
    }

    fn game(n: u128, server: &str) -> PlayingGame {
        PlayingGame {
            account: id(n),
            server: server.to_owned(),
        }
    }

    #[test]
    fn rows_keep_the_order_and_mark_the_current_account() {
        let views = rows(&three(), Some(id(2)), &[], None);
        let names: Vec<&str> = views.iter().map(|view| view.name.as_str()).collect();
        assert_eq!(names, ["Steve", "Alex", "Nox"]);
        let current: Vec<bool> = views.iter().map(|view| view.current).collect();
        assert_eq!(current, [false, true, false]);
        assert!(rows(&three(), None, &[], None).iter().all(|v| !v.current));
    }

    #[test]
    fn a_game_gives_the_playing_state_with_every_server() {
        let playing = [
            game(2, "Выживание"),
            game(2, "Индустрия"),
            game(1, "Песочница"),
        ];
        let views = rows(&three(), Some(id(1)), &playing, None);
        assert_eq!(
            views[0].state,
            RowState::Playing(vec!["Песочница".to_owned()])
        );
        assert_eq!(
            views[1].state,
            RowState::Playing(vec!["Выживание".to_owned(), "Индустрия".to_owned()])
        );
    }

    #[test]
    fn an_ended_session_gives_the_login_state_even_in_a_game() {
        let views = rows(&three(), None, &[game(3, "Выживание")], None);
        assert_eq!(views[2].state, RowState::NeedsLogin);
        assert_eq!(views[0].state, RowState::Idle);
        assert!(!views[2].can_remove);
    }

    #[test]
    fn remove_is_offered_unless_the_account_plays() {
        let views = rows(&three(), Some(id(1)), &[game(2, "Выживание")], None);
        let can: Vec<bool> = views.iter().map(|view| view.can_remove).collect();
        assert_eq!(can, [true, false, true]);
    }

    #[test]
    fn the_question_shows_only_for_the_asked_account_and_never_in_a_game() {
        let views = rows(&three(), Some(id(1)), &[], Some(id(3)));
        let asking: Vec<bool> = views.iter().map(|view| view.confirming).collect();
        assert_eq!(asking, [false, false, true]);
        // The account started to play while the question was open.
        let views = rows(&three(), Some(id(1)), &[game(3, "Выживание")], Some(id(3)));
        assert!(views.iter().all(|view| !view.confirming));
        // The asked account is gone.
        let views = rows(&three(), Some(id(1)), &[], Some(id(9)));
        assert!(views.iter().all(|view| !view.confirming));
    }

    #[test]
    fn a_click_switches_logs_in_or_only_closes() {
        let views = rows(&three(), Some(id(1)), &[], None);
        assert_eq!(row_click(&views[0]), RowClick::Close);
        assert_eq!(row_click(&views[1]), RowClick::Switch(id(2)));
        assert_eq!(row_click(&views[2]), RowClick::Login(id(3)));
        // The account in use with a dead session logs in again.
        let views = rows(&three(), Some(id(3)), &[], None);
        assert_eq!(row_click(&views[2]), RowClick::Login(id(3)));
        // A running game does not stop a switch.
        let views = rows(&three(), Some(id(1)), &[game(2, "Выживание")], None);
        assert_eq!(row_click(&views[1]), RowClick::Switch(id(2)));
    }

    #[test]
    fn the_limit_is_reached_at_the_maximum() {
        assert!(!at_limit(2, 3));
        assert!(at_limit(3, 3));
        assert!(at_limit(4, 3));
    }

    #[test]
    fn removal_moves_to_the_next_account_with_a_live_session() {
        let accounts = three();
        assert_eq!(after_removal(&accounts, id(1)), AfterRemoval::Switch(id(2)));
        // The next one is Nox, who needs a login: wrap round to Steve.
        assert_eq!(after_removal(&accounts, id(2)), AfterRemoval::Switch(id(1)));
        assert_eq!(after_removal(&accounts, id(3)), AfterRemoval::Switch(id(1)));
    }

    #[test]
    fn removal_asks_for_a_login_when_every_other_session_ended() {
        let accounts = vec![
            account(1, "Steve", false),
            account(2, "Alex", true),
            account(3, "Nox", true),
        ];
        assert_eq!(after_removal(&accounts, id(1)), AfterRemoval::Login(id(2)));
    }

    #[test]
    fn removing_the_last_account_leaves_none() {
        let accounts = vec![account(1, "Steve", false)];
        assert_eq!(after_removal(&accounts, id(1)), AfterRemoval::NoAccount);
        assert_eq!(after_removal(&[], id(1)), AfterRemoval::NoAccount);
    }

    #[test]
    fn servers_are_quoted_and_joined() {
        assert_eq!(servers_arg(&["Выживание".to_owned()]), "«Выживание»");
        assert_eq!(servers_arg(&["A".to_owned(), "B".to_owned()]), "«A», «B»");
    }

    fn limit(lang: Lang, max: i64) -> String {
        Localizer::new(lang)
            .get_args("accounts-limit", &[("max", Arg::Num(max))])
            .to_string()
    }

    #[test]
    fn the_limit_line_is_a_plural_in_both_languages() {
        assert_eq!(limit(Lang::Ru, 3), "Не больше трёх аккаунтов");
        assert_eq!(limit(Lang::En, 3), "At most three accounts");
        assert_eq!(limit(Lang::Ru, 1), "Не больше одного аккаунта");
        assert_eq!(limit(Lang::En, 1), "At most one account");
        assert_eq!(limit(Lang::Ru, 8), "Не больше 8 аккаунтов");
        assert_eq!(limit(Lang::Ru, 21), "Не больше 21 аккаунта");
        assert_eq!(limit(Lang::En, 8), "At most 8 accounts");
        assert_eq!(limit(Lang::En, 21), "At most 21 accounts");
    }

    #[test]
    fn the_state_lines_name_the_servers() {
        let ru = Localizer::new(Lang::Ru);
        let en = Localizer::new(Lang::En);
        let one = [
            ("count", Arg::Num(1)),
            ("servers", Arg::from(servers_arg(&["Выживание".to_owned()]))),
        ];
        assert_eq!(
            ru.get_args("accounts-playing", &one),
            "Играет на сервере «Выживание»"
        );
        assert_eq!(
            en.get_args("accounts-playing", &one),
            "Playing on «Выживание»"
        );
        let two = [
            ("count", Arg::Num(2)),
            (
                "servers",
                Arg::from(servers_arg(&["A".to_owned(), "B".to_owned()])),
            ),
        ];
        assert_eq!(
            ru.get_args("accounts-playing", &two),
            "Играет на серверах «A», «B»"
        );
        assert_eq!(ru.get("accounts-needs-login"), "Нужно войти снова");
    }

    #[test]
    fn the_header_count_reads_n_of_m() {
        let args = [("n", Arg::Num(3)), ("max", Arg::Num(3))];
        assert_eq!(
            Localizer::new(Lang::Ru).get_args("accounts-count", &args),
            "3 из 3"
        );
        assert_eq!(
            Localizer::new(Lang::En).get_args("accounts-count", &args),
            "3 of 3"
        );
    }

    #[test]
    fn the_removal_question_names_the_account() {
        let args = [("name", Arg::from("Nox"))];
        assert_eq!(
            Localizer::new(Lang::Ru).get_args("accounts-remove-confirm", &args),
            "Удалить аккаунт Nox? Его сессия на сервере завершится."
        );
        assert_eq!(
            Localizer::new(Lang::En).get_args("accounts-remove-confirm", &args),
            "Remove the account Nox? Its session on the server ends."
        );
    }
}
