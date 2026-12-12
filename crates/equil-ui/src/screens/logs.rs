//! The logs view (E11-E14, E16): the consoles of the debug games, one tab
//! each, in a virtualized list. Game lines are shown as printed; only the
//! launcher's own events carry a time.
//!
//! The lines of a tab live in a [`LineCache`] that a task per tab keeps up to
//! date from the game's [`GameLog`]. The view follows the end of the log unless
//! the player selected text or scrolled up. Lines are never wrapped: the view
//! is as wide as the widest line and scrolls both ways, with scrollbars and
//! with a selection dragged past its edges.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use equil_core::game::{GameEvent, GameOutputLine, OutputStream};
use equil_core::game_log::{DEFAULT_MAX_BYTES, DEFAULT_MAX_LINES, GameLog};
use equil_core::games::{GameEnd, GameKey, GameView};
use gpui::{
    AnyElement, App, Canvas, ClickEvent, Context, Div, Entity, Hitbox, Hsla,
    InteractiveElement as _, IntoElement, ListHorizontalSizingBehavior, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled, UniformListScrollHandle, Window, black,
    div, point, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::app::{CopySource, LauncherModel, Route, close_handler};
use crate::components::{Button, ButtonKind, HeadSource, Scrollbars, head, scrollbars};
use crate::console::line_text;
use crate::frame::title_bar;
use crate::i18n::t;
use crate::icon::{IconName, icon_hover};
use crate::text::selection::{SelectionArea, selectable};
use crate::theme::{Theme, TypeStyle, size, theme};

/// How long "Copy" reads "Copied".
const COPIED_FOR: Duration = Duration::from_secs(2);
/// Output that arrives within this time is drawn in one frame.
const COALESCE: Duration = Duration::from_millis(50);
/// A list this close to its end counts as at the end.
const AT_END_SLACK: Pixels = px(1.0);

// ---------------------------------------------------------------------------
// Pure view logic.
// ---------------------------------------------------------------------------

/// How a game stands, as its tab says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabState {
    /// "В игре".
    Running,
    /// "Завершена".
    Finished,
    /// "Закрылась с ошибкой".
    Failed,
}

/// Whether an exit is an error: neither stopped by the player nor by the
/// launcher (a changed protected file), and not a clean code 0. The same rule
/// words the exit event of the console.
pub fn exit_is_error(code: Option<i32>, stopped: bool, tampered: bool) -> bool {
    !(tampered || stopped || code == Some(0))
}

/// The state of the tab of `game`.
pub fn tab_state(game: &GameView) -> TabState {
    match &game.end {
        None => TabState::Running,
        Some(GameEnd::Exited(exit)) => {
            if exit_is_error(exit.code, exit.stopped, exit.tampered.is_some()) {
                TabState::Failed
            } else {
                TabState::Finished
            }
        }
        Some(GameEnd::Cancelled) => TabState::Finished,
        Some(GameEnd::Failed(_)) => TabState::Failed,
    }
}

/// The keys of the tabs, in start order: the games that have a console.
pub fn tab_keys(games: &[GameView]) -> Vec<GameKey> {
    games
        .iter()
        .filter(|game| game.log.is_some())
        .map(|game| game.key.clone())
        .collect()
}

/// The tab shown: `selected` when it is still there, else the first one.
pub fn resolve_selected(keys: &[GameKey], selected: Option<&GameKey>) -> Option<GameKey> {
    selected
        .filter(|key| keys.contains(key))
        .or_else(|| keys.first())
        .cloned()
}

/// Whether new lines scroll the view to the end: not while text is selected,
/// and not while the player has scrolled up to read.
pub fn should_follow(has_selection: bool, at_end: bool) -> bool {
    !has_selection && at_end
}

/// Whether a list scrolled to `offset_y` (zero or negative) of at most
/// `max_offset_y` shows its end. A list that does not scroll always does.
pub fn is_at_end(offset_y: Pixels, max_offset_y: Pixels) -> bool {
    max_offset_y <= px(0.0) || -offset_y >= max_offset_y - AT_END_SLACK
}

/// How a line is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// Standard output.
    Out,
    /// Standard error.
    Err,
    /// An event of the launcher.
    Event,
    /// The exit of a game with an error.
    EventError,
}

pub fn line_kind(line: &GameOutputLine) -> LineKind {
    match line.stream {
        OutputStream::Stdout => LineKind::Out,
        OutputStream::Stderr => LineKind::Err,
        OutputStream::Event(GameEvent::Exited {
            code,
            stopped,
            tampered,
            ..
        }) if exit_is_error(code, stopped, tampered) => LineKind::EventError,
        OutputStream::Event(_) => LineKind::Event,
    }
}

/// The length of the time and its two spaces at the start of an event line.
/// The time (`HH:MM:SS`) holds no space.
pub fn time_len(event_text: &str) -> usize {
    event_text.find("  ").map_or(0, |at| at + 2)
}

/// The lines of one console as the view holds them: the kept lines of the
/// game's log, caught up from time to time.
pub struct LineCache {
    lines: VecDeque<GameOutputLine>,
    /// The length in chars of each line, beside it.
    widths: VecDeque<usize>,
    /// The line with the most chars: the list is as wide as it.
    widest: usize,
    bytes: usize,
    /// The number of lines of the log taken in so far.
    seen: u64,
    /// The first line is the log's leading `Started` event, never evicted.
    pinned: bool,
    max_lines: usize,
    max_bytes: usize,
}

impl Default for LineCache {
    fn default() -> Self {
        Self::with_limits(DEFAULT_MAX_LINES, DEFAULT_MAX_BYTES)
    }
}

impl LineCache {
    /// A cache that trims like a log with these limits.
    pub fn with_limits(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            widths: VecDeque::new(),
            widest: 0,
            bytes: 0,
            seen: 0,
            pinned: false,
            max_lines,
            max_bytes,
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&GameOutputLine> {
        self.lines.get(index)
    }

    pub fn iter(&self) -> impl Iterator<Item = &GameOutputLine> {
        self.lines.iter()
    }

    /// The index of the line with the most chars, the first of equals. In a
    /// monospaced font that is the widest line, unless a line holds chars of
    /// another width, such as CJK ones from a fallback font.
    pub fn widest(&self) -> usize {
        self.widest
    }

    /// Takes in what `log` printed since the last call. While `hold` is set the
    /// oldest lines stay (up to twice the log's limits), so the lines on screen
    /// do not shift under a selection or a reader.
    pub fn catch_up(&mut self, log: &GameLog, hold: bool) {
        let (new, total) = log.since(self.seen);
        self.absorb(new, total, hold);
    }

    fn absorb(&mut self, new: Vec<GameOutputLine>, total: u64, hold: bool) {
        let unseen = total.saturating_sub(self.seen);
        if (new.len() as u64) < unseen {
            // The log dropped lines this cache never saw: everything it holds
            // is older than the log's oldest line.
            let keep = usize::from(self.pinned);
            self.lines.truncate(keep);
            self.widths.truncate(keep);
            self.bytes = self.lines.iter().map(|l| l.line.len()).sum();
        }
        if self.seen == 0 && self.lines.is_empty() {
            self.pinned = new.first().is_some_and(|l| {
                matches!(l.stream, OutputStream::Event(GameEvent::Started { .. }))
            });
        }
        for line in new {
            self.bytes += line.line.len();
            self.widths.push_back(line.line.chars().count());
            self.lines.push_back(line);
        }
        self.seen = total;
        let room = if hold { 2 } else { 1 };
        let pin = usize::from(self.pinned);
        while (self.lines.len() > self.max_lines.saturating_mul(room)
            || self.bytes > self.max_bytes.saturating_mul(room))
            && self.lines.len() > pin
        {
            let Some(old) = self.lines.remove(pin) else {
                break;
            };
            self.widths.remove(pin);
            self.bytes -= old.line.len();
        }
        self.widest = self
            .widths
            .iter()
            .enumerate()
            .rev()
            .max_by_key(|(_, width)| **width)
            .map_or(0, |(index, _)| index);
    }
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The console of one open tab and the task that follows its log.
struct Live {
    /// Tells a task from the one of an earlier `Live` of the same game.
    id: u64,
    log: GameLog,
    cache: LineCache,
}

/// What the logs view needs between frames.
#[derive(Default)]
pub struct LogsState {
    /// The tab the player picked; the first tab when it is gone or unset.
    pub selected: Option<GameKey>,
    /// Selection of the lines of the tab shown.
    area: Option<Entity<SelectionArea>>,
    scroll: UniformListScrollHandle,
    bars: Scrollbars,
    live: HashMap<GameKey, Live>,
    next_id: u64,
    /// The tab the view has switched to.
    shown: Option<GameKey>,
    copied: bool,
    /// Dropping it cancels the pending reset of "Copied".
    copy_reset: Option<gpui::Task<()>>,
}

impl LogsState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }

    fn at_end(&self) -> bool {
        let handle = self.scroll.0.borrow();
        is_at_end(
            handle.base_handle.offset().y,
            handle.base_handle.max_offset().y,
        )
    }

    fn lines_of(&self, key: &GameKey) -> Option<&LineCache> {
        self.live.get(key).map(|live| &live.cache)
    }
}

impl LauncherModel {
    /// Brings the view in line with the games: the selection area, a cache and a
    /// task per tab, and the tab shown. Runs before every frame of the view and
    /// does not notify.
    fn logs_sync(&mut self, cx: &mut Context<Self>) {
        if self.logs.area.is_none() {
            let area = SelectionArea::new(cx);
            let model = cx.weak_entity();
            let viewport = self.logs.scroll.0.borrow().base_handle.clone();
            area.update(cx, |area, _| {
                area.set_source(Some(Rc::new(move |cx: &App| {
                    model
                        .read_with(cx, |model, cx| model.logs_segments(cx))
                        .unwrap_or_default()
                })));
                area.set_viewport(Some(viewport));
            });
            self.logs.area = Some(area);
        }

        let keys = tab_keys(&self.games);
        self.logs.live.retain(|key, _| keys.contains(key));
        let missing: Vec<(GameKey, GameLog)> = self
            .games
            .iter()
            .filter(|game| !self.logs.live.contains_key(&game.key))
            .filter_map(|game| Some((game.key.clone(), game.log.clone()?)))
            .collect();
        for (key, log) in missing {
            self.follow_log(key, log, cx);
        }

        let current = resolve_selected(&keys, self.logs.selected.as_ref());
        self.logs.selected = current.clone();
        if current != self.logs.shown {
            self.logs.shown = current;
            self.logs.copied = false;
            self.logs.copy_reset = None;
            if let Some(area) = self.logs.area.clone() {
                area.update(cx, |area, cx| area.clear(cx));
            }
            {
                let scroll = self.logs.scroll.0.borrow();
                let y = scroll.base_handle.offset().y;
                scroll.base_handle.set_offset(point(px(0.0), y));
            }
            self.logs.scroll.scroll_to_bottom();
        }
    }

    /// Opens the cache of a console and starts the task that follows it.
    fn follow_log(&mut self, key: GameKey, log: GameLog, cx: &mut Context<Self>) {
        let id = self.logs.next_id;
        self.logs.next_id += 1;
        // Subscribed first: a line pushed meanwhile wakes the task for nothing,
        // never the other way round.
        let mut changes = log.subscribe();
        let mut cache = LineCache::default();
        cache.catch_up(&log, false);
        self.logs.live.insert(key.clone(), Live { id, log, cache });
        cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                // Output that follows at once is drawn together.
                cx.background_executor().timer(COALESCE).await;
                match this.update(cx, |model, cx| model.logs_arrived(&key, id, cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        })
        .detach();
    }

    /// New output in the console of `key`; `false` once the task is not needed.
    fn logs_arrived(&mut self, key: &GameKey, id: u64, cx: &mut Context<Self>) -> bool {
        if self.route != Route::Logs {
            // The view was left: its caches go, and the tasks end on their own.
            self.logs.live.clear();
            self.logs.shown = None;
            return false;
        }
        let has_selection = self
            .logs
            .area
            .as_ref()
            .is_some_and(|area| area.read(cx).has_selection());
        let follow = should_follow(has_selection, self.logs.at_end());
        let Some(live) = self.logs.live.get_mut(key).filter(|live| live.id == id) else {
            return false;
        };
        live.cache.catch_up(&live.log, !follow);
        if self.logs.shown.as_ref() == Some(key) {
            if follow {
                self.logs.scroll.scroll_to_bottom();
            }
            // A selection held past the end scrolls on to the new lines.
            if let Some(area) = self.logs.area.clone() {
                area.update(cx, |area, cx| area.resume_autoscroll(cx));
            }
            cx.notify();
        }
        true
    }

    /// Every kept line of the tab shown, as it reads on screen: the source of
    /// Ctrl+A.
    fn logs_segments(&self, cx: &App) -> Vec<SharedString> {
        let offset = self.config.utc_offset_secs;
        self.logs
            .shown
            .as_ref()
            .and_then(|key| self.logs.lines_of(key))
            .map(|cache| {
                cache
                    .iter()
                    .map(|line| SharedString::from(line_text(line, offset, cx)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Shows the console of `key`.
    pub fn select_log_tab(&mut self, key: &GameKey, cx: &mut Context<Self>) {
        if self.logs.live.contains_key(key) {
            self.logs.selected = Some(key.clone());
            cx.notify();
        }
    }

    /// Closes the tab of an ended game; the last one closes the view.
    pub fn close_log_tab(&mut self, key: &GameKey, cx: &mut Context<Self>) {
        let ended = self
            .games
            .iter()
            .any(|game| game.key == *key && game.end.is_some());
        if !ended {
            return;
        }
        self.forget_game(key);
        if tab_keys(&self.games).is_empty() {
            self.leave_logs(cx);
        } else {
            cx.notify();
        }
    }

    /// "Назад": the ended games are forgotten and the main screen is back.
    pub fn leave_logs(&mut self, cx: &mut Context<Self>) {
        let ended: Vec<GameKey> = self
            .games
            .iter()
            .filter(|game| game.log.is_some() && game.end.is_some())
            .map(|game| game.key.clone())
            .collect();
        for key in &ended {
            self.forget_game(key);
        }
        self.logs.live.clear();
        self.logs.shown = None;
        self.logs.copied = false;
        self.logs.copy_reset = None;
        // A bar hovered on the way out must not hold the bars on return.
        self.logs.bars = Scrollbars::default();
        self.set_route(Route::Main, cx);
    }

    /// Drops an ended game from the registry and from this view of it.
    fn forget_game(&mut self, key: &GameKey) {
        if let Some(core) = &self.core {
            core.games.forget(key);
        }
        self.games
            .retain(|game| game.key != *key || game.end.is_none());
        self.logs.live.remove(key);
    }

    /// "Скопировать": the whole console of the tab shown.
    fn copy_log(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.logs.shown.clone() else {
            return;
        };
        self.copy_source(&CopySource::GameLog(key), cx);
        self.logs.copied = true;
        self.logs.copy_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            this.update(cx, |model, cx| {
                model.logs.copied = false;
                model.logs.copy_reset = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// Drawing.
// ---------------------------------------------------------------------------

/// What one tab shows.
struct TabView {
    key: GameKey,
    server: SharedString,
    account: SharedString,
    state: TabState,
    selected: bool,
    head: HeadSource,
}

fn state_id(state: TabState) -> &'static str {
    match state {
        TabState::Running => "logs-state-running",
        TabState::Finished => "logs-state-finished",
        TabState::Failed => "logs-state-error",
    }
}

fn state_color(state: TabState, t: &Theme) -> Hsla {
    match state {
        TabState::Running => t.green,
        TabState::Finished => t.muted,
        TabState::Failed => t.red,
    }
}

/// The whole window on [`Route::Logs`](crate::app::Route::Logs).
pub fn render(model: &Entity<LauncherModel>, window: &mut Window, cx: &mut App) -> AnyElement {
    model.update(cx, |model, cx| model.logs_sync(cx));
    let t = *theme(cx);

    let (games, shown, area, scroll, bars, copied, lines) = {
        let m = model.read(cx);
        let shown = m.logs.shown.clone();
        let lines = shown
            .as_ref()
            .and_then(|key| m.logs.lines_of(key))
            .map(|cache| Lines {
                count: cache.len(),
                widest: cache.widest(),
            })
            .unwrap_or_default();
        let games: Vec<(GameView, bool)> = m
            .games
            .iter()
            .filter(|game| game.log.is_some())
            .map(|game| {
                let known = m
                    .accounts
                    .iter()
                    .any(|row| row.info.uuid == game.key.account);
                (game.clone(), known)
            })
            .collect();
        (
            games,
            shown,
            m.logs.area.clone(),
            m.logs.scroll.clone(),
            m.logs.bars.clone(),
            m.logs.copied,
            lines,
        )
    };
    let tabs: Vec<TabView> = games
        .into_iter()
        .map(|(game, known)| {
            let head = if known {
                let account = game.key.account;
                model.update(cx, |model, cx| model.head(account, 20, window, cx))
            } else {
                HeadSource::from_name(&game.username)
            };
            TabView {
                selected: shown.as_ref() == Some(&game.key),
                state: tab_state(&game),
                server: SharedString::from(game.profile_name.clone()),
                account: SharedString::from(game.username.clone()),
                key: game.key,
                head,
            }
        })
        .collect();

    // The bars stay while a selection is dragged, which may scroll the view.
    let keep = area
        .as_ref()
        .is_some_and(|area| area.read(cx).is_dragging());
    let bars = scrollbars(&scroll.0.borrow().base_handle, &bars, keep, &t);
    let bar = header(model, copied, window, cx);
    let tabs_row = div()
        .flex()
        .flex_row()
        .flex_none()
        .gap(px(6.0))
        .pl(px(16.0))
        .pr(size::CONTENT_PAD)
        .py(px(8.0))
        .border_b_1()
        .border_color(t.line)
        .overflow_x_hidden()
        .children(
            tabs.into_iter()
                .enumerate()
                .map(|(index, tab)| tab_element(index, tab, model, &t, cx)),
        );

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(t.bg)
        .child(bar)
        .child(tabs_row)
        .child(log_pane(model, shown, area, &scroll, bars, lines, &t))
        .into_any_element()
}

/// The title bar: "Назад", "Логи", "Скопировать" and the window buttons.
fn header(
    model: &Entity<LauncherModel>,
    copied: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let back = {
        let model = model.clone();
        Button::new("logs-back", t(cx, "logs-back"), ButtonKind::Ghost)
            .icon(IconName::ArrowLeft)
            .small()
            .on_click(move |_, _, cx| model.update(cx, |model, cx| model.leave_logs(cx)))
    };
    let (copy_icon, copy_id) = if copied {
        (IconName::Check, "common-copied")
    } else {
        (IconName::Copy, "common-copy")
    };
    let copy = {
        let model = model.clone();
        Button::new("logs-copy", t(cx, copy_id), ButtonKind::Secondary)
            .icon(copy_icon)
            .small()
            .on_click(move |_, _, cx| model.update(cx, |model, cx| model.copy_log(cx)))
    };
    // The title sits in the bar that drags the window, so it is no selection.
    let left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(div().occlude().child(back))
        .child(
            div()
                .text_body()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(t(cx, "logs-title")),
        )
        .into_any_element();
    let right = div().occlude().child(copy).into_any_element();
    title_bar(left, right, close_handler(model), window, cx)
}

/// One tab: the game's head, its server, account and state, and for an ended
/// game the ✕ that closes it.
fn tab_element(
    index: usize,
    tab: TabView,
    model: &Entity<LauncherModel>,
    t_: &Theme,
    cx: &App,
) -> Div {
    let ended = tab.state != TabState::Running;
    let color = state_color(tab.state, t_);
    let select = {
        let (model, key) = (model.clone(), tab.key.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            model.update(cx, |model, cx| model.select_log_tab(&key, cx));
        }
    };
    let body = div()
        .id(("logs-tab", index))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .cursor_pointer()
        .on_click(select)
        .child(head(tab.head, size::HEAD_MD, None))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(15.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(if tab.selected { t_.gold_text } else { t_.text })
                        .child(tab.server),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .text_small()
                        .whitespace_nowrap()
                        .text_color(t_.muted)
                        .child(tab.account)
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .text_color(color)
                                .child(div().size(px(5.0)).rounded_full().bg(color))
                                .child(t(cx, state_id(tab.state))),
                        ),
                ),
        );

    let close = ended.then(|| {
        let (model, key) = (model.clone(), tab.key.clone());
        let group = SharedString::from(format!("logs-tab-close-{index}"));
        div()
            .id(("logs-tab-close", index))
            .group(group.clone())
            .flex()
            .items_center()
            .justify_center()
            .ml(px(4.0))
            .size(px(20.0))
            .rounded(px(5.0))
            .text_color(t_.muted)
            .cursor_pointer()
            .hover(|s| s.bg(t_.raised))
            .on_click(move |_, _, cx| {
                model.update(cx, |model, cx| model.close_log_tab(&key, cx));
            })
            .child(icon_hover(IconName::X, t_.muted, t_.text, group).size(size::ICON_SM))
    });

    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .h(size::LOGS_TAB_H)
        .pl(px(8.0))
        .pr(px(10.0))
        .rounded(size::RADIUS_MD)
        .border_1()
        .border_color(if tab.selected {
            t_.gold_tint_35
        } else {
            t_.line
        })
        .when(tab.selected, |el| el.bg(t_.gold_tint_7))
        .when(ended && !tab.selected, |el| el.opacity(0.7))
        .child(body)
        .children(close)
}

/// How many lines the tab shown has, and which one is the widest.
#[derive(Clone, Copy, Default)]
struct Lines {
    count: usize,
    widest: usize,
}

/// The lines on black, in mono 12/18, with the scrollbars in the padding.
fn log_pane(
    model: &Entity<LauncherModel>,
    shown: Option<GameKey>,
    area: Option<Entity<SelectionArea>>,
    scroll: &UniformListScrollHandle,
    bars: Canvas<Hitbox>,
    lines: Lines,
    t_: &Theme,
) -> Div {
    let pane = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .bg(black())
        .pl(px(16.0))
        .pr(size::CONTENT_PAD)
        .py(px(10.0))
        .text_mono()
        .text_color(t_.text);
    let (Some(key), Some(area)) = (shown, area) else {
        return pane;
    };
    let (model, t_) = (model.clone(), *t_);
    let list = uniform_list("logs-lines", lines.count, move |range, _, cx| {
        let offset = model.read(cx).config.utc_offset_secs;
        let lines: Vec<(usize, GameOutputLine)> = {
            let Some(cache) = model.read(cx).logs.lines_of(&key) else {
                return Vec::new();
            };
            range
                .filter_map(|ix| Some((ix, cache.get(ix)?.clone())))
                .collect()
        };
        lines
            .into_iter()
            .map(|(ix, line)| {
                let text = line_text(&line, offset, cx);
                line_row(&area, ix, &line, text, &t_)
            })
            .collect::<Vec<_>>()
    })
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(Some(lines.widest))
    .track_scroll(scroll)
    .flex_1();
    // The bars first: a press on them must be taken before the lines see it.
    pane.child(bars).child(list)
}

/// One line: one row of 18 px, never wrapped, so the rows stay uniform, and
/// as wide as its text, so the widest row gives the width of the view.
fn line_row(
    area: &Entity<SelectionArea>,
    index: usize,
    line: &GameOutputLine,
    text: String,
    t: &Theme,
) -> Div {
    let kind = line_kind(line);
    let color = match kind {
        LineKind::Out => t.text,
        LineKind::Err | LineKind::EventError => t.red,
        LineKind::Event => t.gold,
    };
    let split = match kind {
        LineKind::Event | LineKind::EventError => time_len(&text),
        LineKind::Out | LineKind::Err => 0,
    };
    let mut text_el = selectable(area, index, text);
    if split > 0 {
        text_el = text_el.runs(vec![(0..split, t.muted)]);
    }
    div()
        .h(px(18.0))
        .flex_none()
        .whitespace_nowrap()
        .text_color(color)
        .child(text_el)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::SystemTime;

    use equil_core::game::GameExit;
    use equil_core::instance::InstanceError;
    use uuid::Uuid;

    use super::*;

    fn key(profile: &str, account: u128) -> GameKey {
        GameKey {
            profile_id: profile.to_owned(),
            account: Uuid::from_u128(account),
        }
    }

    fn view(key: GameKey, log: bool, end: Option<GameEnd>) -> GameView {
        GameView {
            key,
            profile_name: "Survival".to_owned(),
            username: "Steve".to_owned(),
            phase: Default::default(),
            progress: Default::default(),
            log: log.then(GameLog::new),
            end,
        }
    }

    fn exit(code: Option<i32>, stopped: bool, tampered: bool) -> Option<GameEnd> {
        Some(GameEnd::Exited(GameExit {
            code,
            tampered: tampered.then(|| PathBuf::from("mods/a.jar")),
            stopped,
            session_ok: true,
        }))
    }

    fn state(end: Option<GameEnd>) -> TabState {
        tab_state(&view(key("a", 1), true, end))
    }

    fn out(text: &str) -> GameOutputLine {
        GameOutputLine {
            stream: OutputStream::Stdout,
            line: text.to_owned(),
        }
    }

    /// The logs view in a window, on one running game whose log holds
    /// `lines`.
    fn logs_window(
        cx: &mut gpui::TestAppContext,
        lines: &[String],
    ) -> (
        tempfile::TempDir,
        Entity<LauncherModel>,
        gpui::WindowHandle<crate::app::Root>,
    ) {
        let (dir, model) = crate::app::test_support::model(cx, Vec::new());
        let game = view(key("a", 1), true, None);
        if let Some(log) = &game.log {
            for line in lines {
                log.push(out(line));
            }
        }
        model.update(cx, |model, cx| {
            model.games.push(game);
            model.set_route(Route::Logs, cx);
        });
        let window = cx.add_window(|window, cx| crate::app::Root::new(model.clone(), window, cx));
        cx.run_until_parked();
        (dir, model, window)
    }

    #[gpui::test]
    fn a_press_on_a_scrollbar_of_the_log_keeps_the_selection(cx: &mut gpui::TestAppContext) {
        let lines = vec!["0123456789".repeat(30); 200];
        let (_dir, model, window) = logs_window(cx, &lines);
        let (area, scroll) = model.read_with(cx, |model, _| {
            (model.logs.area(), model.logs.scroll.clone())
        });
        let area = area.expect("the logs view drew");
        let handle = scroll.0.borrow().base_handle.clone();
        assert!(
            handle.max_offset().x > px(0.0),
            "long lines scroll sideways"
        );
        assert!(handle.max_offset().y > px(0.0));
        area.update(cx, |area, cx| area.select_all(cx));

        // The vertical track: the padding right of the lines.
        let view_bounds = handle.bounds();
        let track = gpui::point(
            view_bounds.right() + size::CONTENT_PAD / 2.0,
            view_bounds.center().y,
        );
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        let none = gpui::Modifiers::none();
        cx.simulate_mouse_down(track, gpui::MouseButton::Left, none);
        cx.simulate_mouse_up(track, gpui::MouseButton::Left, none);

        assert!(area.read_with(&cx, |area, _| area.has_selection()));
        assert!(handle.offset().y < px(0.0), "the press scrolled the log");
    }

    #[test]
    fn a_running_game_is_in_game() {
        assert_eq!(state(None), TabState::Running);
    }

    #[test]
    fn a_clean_or_stopped_exit_is_finished() {
        assert_eq!(state(exit(Some(0), false, false)), TabState::Finished);
        assert_eq!(state(exit(None, true, false)), TabState::Finished);
        assert_eq!(state(exit(Some(137), true, false)), TabState::Finished);
        assert_eq!(state(Some(GameEnd::Cancelled)), TabState::Finished);
    }

    #[test]
    fn a_bad_code_or_a_signal_is_an_error() {
        assert_eq!(state(exit(Some(1), false, false)), TabState::Failed);
        assert_eq!(state(exit(Some(-1), false, false)), TabState::Failed);
        assert_eq!(state(exit(None, false, false)), TabState::Failed);
        let failed = Some(GameEnd::Failed(Arc::new(InstanceError::AlreadyPlaying)));
        assert_eq!(state(failed), TabState::Failed);
    }

    #[test]
    fn a_game_the_launcher_stopped_is_not_an_error() {
        assert_eq!(state(exit(Some(1), false, true)), TabState::Finished);
    }

    #[test]
    fn the_exit_event_is_red_by_the_same_rule_as_the_tab() {
        for (code, stopped, tampered) in [
            (Some(0), false, false),
            (Some(1), false, false),
            (None, false, false),
            (None, true, false),
            (Some(1), false, true),
        ] {
            let event = GameEvent::Exited {
                at: SystemTime::UNIX_EPOCH,
                code,
                stopped,
                tampered,
            };
            let line = GameOutputLine {
                stream: OutputStream::Event(event),
                line: String::new(),
            };
            let failed = state(exit(code, stopped, tampered)) == TabState::Failed;
            assert_eq!(line_kind(&line) == LineKind::EventError, failed);
        }
    }

    #[test]
    fn lines_are_coloured_by_their_stream() {
        let err = GameOutputLine {
            stream: OutputStream::Stderr,
            line: "boom".to_owned(),
        };
        let started = GameOutputLine {
            stream: OutputStream::Event(GameEvent::Started {
                at: SystemTime::UNIX_EPOCH,
            }),
            line: String::new(),
        };
        assert_eq!(line_kind(&out("hi")), LineKind::Out);
        assert_eq!(line_kind(&err), LineKind::Err);
        assert_eq!(line_kind(&started), LineKind::Event);
    }

    #[test]
    fn the_time_of_an_event_line_is_its_prefix() {
        assert_eq!(time_len("14:02:11  Game started"), 10);
        assert_eq!(time_len("14:02:11  Игра запущена"), 10);
        assert_eq!(time_len("no time"), 0);
        assert_eq!(time_len(""), 0);
    }

    #[test]
    fn tabs_follow_the_start_order_and_skip_games_without_a_console() {
        let games = [
            view(key("b", 1), true, None),
            view(key("a", 1), false, None),
            view(key("a", 2), true, exit(Some(1), false, false)),
            view(key("c", 1), true, None),
        ];
        assert_eq!(tab_keys(&games), [key("b", 1), key("a", 2), key("c", 1)]);
        assert!(tab_keys(&[]).is_empty());
    }

    #[test]
    fn the_selected_tab_is_kept_while_it_exists() {
        let keys = [key("a", 1), key("b", 1), key("c", 1)];
        assert_eq!(
            resolve_selected(&keys, Some(&key("b", 1))),
            Some(key("b", 1))
        );
        // Gone or unset: the first tab.
        assert_eq!(
            resolve_selected(&keys, Some(&key("x", 1))),
            Some(key("a", 1))
        );
        assert_eq!(resolve_selected(&keys, None), Some(key("a", 1)));
        assert_eq!(resolve_selected(&[], Some(&key("a", 1))), None);
    }

    #[test]
    fn the_view_follows_the_end_unless_text_is_selected_or_scrolled_up() {
        assert!(should_follow(false, true));
        assert!(!should_follow(true, true));
        assert!(!should_follow(false, false));
        assert!(!should_follow(true, false));
    }

    #[test]
    fn the_end_is_the_end_within_a_pixel() {
        // Not scrollable.
        assert!(is_at_end(px(0.0), px(0.0)));
        assert!(is_at_end(px(0.0), px(-3.0)));
        // Scrollable: offsets are negative, down to -max.
        assert!(is_at_end(px(-500.0), px(500.0)));
        assert!(is_at_end(px(-499.5), px(500.0)));
        assert!(!is_at_end(px(-498.0), px(500.0)));
        assert!(!is_at_end(px(0.0), px(500.0)));
    }

    fn log_of(lines: &[&str], max_lines: usize, max_bytes: usize) -> GameLog {
        let log = GameLog::with_limits(max_lines, max_bytes);
        for line in lines {
            log.push(out(line));
        }
        log
    }

    fn texts(cache: &LineCache) -> Vec<&str> {
        cache.iter().map(|line| line.line.as_str()).collect()
    }

    #[test]
    fn the_cache_takes_in_only_what_is_new() {
        let log = log_of(&["a", "b"], 10, 100);
        let mut cache = LineCache::with_limits(10, 100);
        cache.catch_up(&log, false);
        assert_eq!(texts(&cache), ["a", "b"]);
        log.push(out("c"));
        cache.catch_up(&log, false);
        cache.catch_up(&log, false);
        assert_eq!(texts(&cache), ["a", "b", "c"]);
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.get(1).map(|l| l.line.as_str()), Some("b"));
        assert!(cache.get(3).is_none());
    }

    #[test]
    fn the_cache_trims_like_the_log() {
        let log = log_of(&[], 3, 100);
        let mut cache = LineCache::with_limits(3, 100);
        for line in ["a", "b", "c", "d", "e"] {
            log.push(out(line));
            cache.catch_up(&log, false);
        }
        assert_eq!(texts(&cache), ["c", "d", "e"]);
        assert_eq!(
            texts(&cache),
            log.lines()
                .iter()
                .map(|l| l.line.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_cache_keeps_a_leading_started_like_the_log() {
        let started = GameOutputLine {
            stream: OutputStream::Event(GameEvent::Started {
                at: std::time::SystemTime::UNIX_EPOCH,
            }),
            line: "started".to_owned(),
        };
        let log = GameLog::with_limits(3, 100);
        let mut cache = LineCache::with_limits(3, 100);
        log.push(started);
        cache.catch_up(&log, false);
        for line in ["a", "b", "c", "d", "e"] {
            log.push(out(line));
            cache.catch_up(&log, false);
        }
        assert_eq!(texts(&cache), ["started", "d", "e"]);
        let kept = log.lines();
        assert_eq!(
            texts(&cache),
            kept.iter().map(|l| l.line.as_str()).collect::<Vec<_>>()
        );
        // Lines the cache never saw: it still keeps the pinned line.
        for line in ["f", "g", "h", "i"] {
            log.push(out(line));
        }
        cache.catch_up(&log, false);
        let kept = log.lines();
        assert_eq!(
            texts(&cache),
            kept.iter().map(|l| l.line.as_str()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_cache_trims_by_bytes() {
        let mut cache = LineCache::with_limits(10, 6);
        let log = log_of(&["aaa", "bbb", "ccc"], 10, 6);
        cache.catch_up(&log, false);
        assert_eq!(texts(&cache), ["bbb", "ccc"]);
    }

    #[test]
    fn a_log_that_dropped_unseen_lines_replaces_the_cache() {
        let log = log_of(&["a", "b"], 3, 100);
        let mut cache = LineCache::with_limits(3, 100);
        cache.catch_up(&log, false);
        for line in ["c", "d", "e", "f", "g"] {
            log.push(out(line));
        }
        cache.catch_up(&log, false);
        assert_eq!(texts(&cache), ["e", "f", "g"]);
    }

    #[test]
    fn the_widest_line_is_the_one_with_the_most_chars() {
        let mut cache = LineCache::with_limits(10, 100);
        assert_eq!(cache.widest(), 0);
        // Chars, not bytes: "ййй" is 6 bytes but 3 chars.
        cache.catch_up(
            &log_of(&["ab", "ййй", "abcd", "abc", "abcd"], 10, 100),
            false,
        );
        assert_eq!(cache.widest(), 2);
    }

    #[test]
    fn the_widest_line_follows_the_trimming() {
        let log = log_of(&[], 3, 100);
        let mut cache = LineCache::with_limits(3, 100);
        for line in ["a", "abcdef", "ab", "abc"] {
            log.push(out(line));
            cache.catch_up(&log, false);
        }
        assert_eq!(texts(&cache), ["abcdef", "ab", "abc"]);
        assert_eq!(cache.widest(), 0);
        log.push(out("a"));
        cache.catch_up(&log, false);
        // "abcdef" is gone: "abc" is the widest now.
        assert_eq!(texts(&cache), ["ab", "abc", "a"]);
        assert_eq!(cache.widest(), 1);
        // Lines the cache never saw replace it.
        for line in ["abcd", "a", "a", "a"] {
            log.push(out(line));
        }
        cache.catch_up(&log, false);
        assert_eq!(texts(&cache), ["a", "a", "a"]);
        assert_eq!(cache.widest(), 0);
    }

    #[test]
    fn held_lines_keep_the_oldest_up_to_twice_the_limit() {
        let log = log_of(&[], 3, 100);
        let mut cache = LineCache::with_limits(3, 100);
        for line in ["a", "b", "c", "d", "e"] {
            log.push(out(line));
            cache.catch_up(&log, true);
        }
        assert_eq!(texts(&cache), ["a", "b", "c", "d", "e"]);
        log.push(out("f"));
        log.push(out("g"));
        cache.catch_up(&log, true);
        assert_eq!(texts(&cache), ["b", "c", "d", "e", "f", "g"]);
        cache.catch_up(&log, false);
        assert_eq!(texts(&cache), ["e", "f", "g"]);
    }
}
