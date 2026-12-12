//! Selectable text: one selection at a time across the texts of a view,
//! made with the mouse, copied with Ctrl+C (Cmd on macOS), selected whole
//! with Ctrl+A and cleared with Esc or a click elsewhere. A double click
//! selects a word, a triple click a whole text, and Shift+click extends the
//! selection. Controls never start a selection: only `selectable` texts do.
//!
//! A view owns one [`SelectionArea`]; each text in it is a [`selectable`]
//! with its reading-order index. The range logic lives in `model`, the
//! mouse hit-testing in `hit`, the highlight merging in `highlight` and a
//! drag past the edge of a scrolled view in `edge`.

mod edge;
mod highlight;
mod hit;
mod model;

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Element,
    ElementId, Entity, EntityId, Global, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, SharedString, StyledText, Task, TextLayout,
    WeakEntity, Window, actions,
};

use self::hit::{Hit, Slot};
use self::model::{Caret, Selection};
use crate::text::{primary, word};
use crate::theme::theme;

actions!(selection, [Copy, SelectAll, ClearSelection]);

/// All segments of a virtualized view, in reading order.
pub type Source = Rc<dyn Fn(&App) -> Vec<SharedString>>;

/// Binds Ctrl+C, Ctrl+A (Cmd on macOS) and Esc, and handles them for the
/// whole app. A focused text input handles the same actions itself first, and
/// passes Ctrl+C on when it has nothing selected.
pub fn bind_keys(cx: &mut App) {
    let bindings: [(&str, Box<dyn gpui::Action>); 3] = [
        ("secondary-c", Box::new(Copy)),
        ("secondary-a", Box::new(SelectAll)),
        ("escape", Box::new(ClearSelection)),
    ];
    for (keys, action) in bindings {
        match KeyBinding::load(keys, action, None, false, None, cx) {
            Ok(binding) => cx.bind_keys([binding]),
            Err(err) => tracing::error!("selection key binding {keys}: {err}"),
        }
    }
    cx.on_action(|_: &Copy, cx| {
        copy_selection(cx);
    });
    cx.on_action(|_: &SelectAll, cx| select_all_in_focus(cx));
    cx.on_action(|_: &ClearSelection, cx| clear_live(cx));
}

/// Copies the one live selection to the clipboard, if there is one.
pub fn copy_selection(cx: &mut App) -> bool {
    let Some(area) = live_area(cx) else {
        return false;
    };
    let Some(text) = area.read(cx).selected_text(cx) else {
        return false;
    };
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    true
}

/// Which area holds the one live selection and which one the pointer last
/// touched (the target of Ctrl+A).
#[derive(Default)]
struct Hub {
    selected: Option<WeakEntity<SelectionArea>>,
    touched: Option<WeakEntity<SelectionArea>>,
}

impl Global for Hub {}

fn live_area(cx: &App) -> Option<Entity<SelectionArea>> {
    cx.try_global::<Hub>()?.selected.as_ref()?.upgrade()
}

fn clear_live(cx: &mut App) {
    // Every painted segment registers this listener: only the first call of a
    // press finds a selection, the rest leave the windows alone.
    if let Some(area) = live_area(cx)
        && area.read(cx).holds_selection()
    {
        area.update(cx, |area, cx| area.clear(cx));
    }
}

fn select_all_in_focus(cx: &mut App) {
    let hub = cx.default_global::<Hub>();
    let target = hub
        .touched
        .as_ref()
        .and_then(WeakEntity::upgrade)
        .or_else(|| hub.selected.as_ref().and_then(WeakEntity::upgrade));
    if let Some(area) = target {
        area.update(cx, |area, cx| area.select_all(cx));
    }
}

/// Makes `this` the owner of the one selection, clearing the previous owner.
fn claim(this: WeakEntity<SelectionArea>, id: EntityId, cx: &mut App) {
    let previous = cx.default_global::<Hub>().selected.take();
    if let Some(other) = previous.and_then(|weak| weak.upgrade())
        && other.entity_id() != id
    {
        other.update(cx, |area, cx| area.drop_selection(cx));
    }
    cx.default_global::<Hub>().selected = Some(this);
}

fn touch(area: &Entity<SelectionArea>, cx: &mut App) {
    let hub = cx.default_global::<Hub>();
    let same = hub
        .touched
        .as_ref()
        .is_some_and(|weak| weak.entity_id() == area.entity_id());
    if !same {
        hub.touched = Some(area.downgrade());
    }
}

/// A text painted this frame.
struct Frame {
    /// Held also by the frame's mouse listeners, which GPUI drops once the
    /// frame is replaced: a dead token means the text is no longer on screen.
    alive: Weak<()>,
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    layout: TextLayout,
    text: SharedString,
    /// Continues the line of the text before it: no line break is copied
    /// between them.
    joined: bool,
}

/// How a drag grows the selection of the press that began it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Grain {
    /// After a single click: char by char.
    Char,
    /// After a double click: by whole words, from the word it selected.
    Word(Range<Caret>),
    /// After three or more clicks: by whole texts, from the text it
    /// selected.
    Text(Range<Caret>),
}

/// The selection state of one view: card, dialog, modal, content pane or log.
pub struct SelectionArea {
    selection: Option<Selection>,
    dragging: bool,
    grain: Grain,
    last_drag: Option<Point<Pixels>>,
    source: Option<Source>,
    frames: BTreeMap<usize, Frame>,
    /// The scrolled view the texts are in, if the area scrolls with a drag.
    viewport: Option<ScrollHandle>,
    /// Scrolls the viewport while a drag stays past its edge.
    autoscroll: Option<Task<()>>,
    /// Texts were painted since the last step of the autoscroll, so their
    /// bounds show where it scrolled to.
    fresh: bool,
    /// Steps of the autoscroll in a row that waited for a paint.
    stale_steps: u32,
}

/// More frames than this are pruned of dead ones on registration.
const PRUNE_ABOVE: usize = 512;
/// How often the autoscroll steps: once a frame at 60 Hz.
const AUTOSCROLL_TICK: Duration = Duration::from_millis(16);
/// The autoscroll stops after this many steps without a paint, about half a
/// second: a window that stopped drawing, such as a minimised one, is not
/// polled. The next move of the pointer starts it again.
const MAX_STALE_STEPS: u32 = 30;

impl SelectionArea {
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            selection: None,
            dragging: false,
            grain: Grain::Char,
            last_drag: None,
            source: None,
            frames: BTreeMap::new(),
            viewport: None,
            autoscroll: None,
            fresh: false,
            stale_steps: 0,
        })
    }

    /// The scrolled view the texts are painted in. A drag then selects only
    /// what is on screen, and past an edge of the view it scrolls the view
    /// that way, faster the further past, until the button goes up.
    pub fn set_viewport(&mut self, viewport: Option<ScrollHandle>) {
        self.viewport = viewport;
    }

    /// Whether the mouse is making a selection: a press on a text, until the
    /// button goes up.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// The texts of the viewport changed, as when a log grew: a drag held
    /// past an edge scrolls on, though the pointer does not move.
    pub fn resume_autoscroll(&mut self, cx: &mut Context<Self>) {
        self.start_autoscroll(cx);
    }

    /// All segments of a virtualized view: Ctrl+A and Ctrl+C then cover the
    /// lines that are not on screen too. Without it only the painted texts
    /// count.
    pub fn set_source(&mut self, source: Option<Source>) {
        self.source = source;
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let segments = self.segments(cx);
        let all = model::select_all(segments.iter().map(|(i, t)| (*i, t.as_str())));
        self.drag_ended();
        match all {
            Some(all) => {
                claim(cx.weak_entity(), cx.entity_id(), cx);
                self.selection = Some(all);
                self.share(cx);
            }
            None => self.selection = None,
        }
        refresh(cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.drop_selection(cx);
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some_and(|s| !s.is_empty())
    }

    /// The selected text, the segments joined with `\n`; a
    /// [joined](SelectableText::joined) segment continues the previous line
    /// instead.
    pub fn selected_text(&self, cx: &App) -> Option<String> {
        let segments = self.segments(cx);
        self.selection?
            .extract(segments.iter().map(|(i, t)| (*i, t.as_str())), |index| {
                self.is_joined(index)
            })
    }

    /// Offers the selected text as the PRIMARY selection, where there is one.
    fn share(&self, cx: &App) {
        if let Some(text) = self.selected_text(cx) {
            primary::write(text, cx);
        }
    }

    /// A selection or a press that may still become one (also an empty one).
    fn holds_selection(&self) -> bool {
        self.selection.is_some()
    }

    fn drop_selection(&mut self, cx: &mut Context<Self>) {
        self.reset();
        refresh(cx);
    }

    fn reset(&mut self) {
        self.selection = None;
        self.drag_ended();
    }

    fn drag_ended(&mut self) {
        self.dragging = false;
        self.grain = Grain::Char;
        self.last_drag = None;
        self.autoscroll = None;
    }

    /// Index and text of every segment: the source's, else the painted ones.
    fn segments(&self, cx: &App) -> Vec<(usize, SharedString)> {
        match &self.source {
            Some(source) => source(cx).into_iter().enumerate().collect(),
            None => self
                .frames
                .iter()
                .filter(|(_, frame)| frame.alive.strong_count() > 0)
                .map(|(index, frame)| (*index, frame.text.clone()))
                .collect(),
        }
    }

    /// Whether the painted text with this index continues the line of the
    /// one before it.
    fn is_joined(&self, index: usize) -> bool {
        self.painted(index).is_some_and(|frame| frame.joined)
    }

    /// The text with this index, if it is on screen.
    fn painted(&self, index: usize) -> Option<&Frame> {
        self.frames
            .get(&index)
            .filter(|frame| frame.alive.strong_count() > 0)
    }

    /// Whether the pointer is over one of the texts on screen.
    fn is_hovered(&self, window: &Window) -> bool {
        self.frames
            .values()
            .any(|frame| frame.alive.strong_count() > 0 && frame.hitbox.is_hovered(window))
    }

    /// The word around `at` in its text.
    fn word_around(&self, at: Caret) -> Range<Caret> {
        let word = self
            .painted(at.segment)
            .map_or(at.offset..at.offset, |frame| {
                word::word_at(&frame.text, at.offset)
            });
        Caret::new(at.segment, word.start)..Caret::new(at.segment, word.end)
    }

    /// The whole text with this index (a label, a paragraph, a log line),
    /// with the texts joined to its line.
    fn text_around(&self, index: usize) -> Range<Caret> {
        let mut first = index;
        while self.is_joined(first)
            && let Some(prev) = first.checked_sub(1)
            && self.painted(prev).is_some()
        {
            first = prev;
        }
        let mut last = index;
        while let Some(next) = last.checked_add(1)
            && self.is_joined(next)
        {
            last = next;
        }
        let len = self.painted(last).map_or(0, |frame| frame.text.len());
        Caret::new(first, 0)..Caret::new(last, len)
    }

    /// The selected byte range of the text with this index.
    fn range_for(&self, index: usize, text: &str) -> Option<Range<usize>> {
        self.selection?.range_in(index, text)
    }

    fn register(&mut self, index: usize, frame: Frame) {
        if self.frames.len() > PRUNE_ABOVE {
            self.frames.retain(|_, f| f.alive.strong_count() > 0);
        }
        self.frames.insert(index, frame);
        self.fresh = true;
    }

    /// A left press on a text at `at`, the `clicks`-th in a row. One click
    /// puts the anchor of a new selection, or with `extend` (Shift) moves the
    /// head of the selection there is; two select the word under the
    /// pointer, three or more the whole text.
    fn press(&mut self, at: Caret, clicks: usize, extend: bool, cx: &mut Context<Self>) {
        claim(cx.weak_entity(), cx.entity_id(), cx);
        let (selection, grain) = match clicks {
            0 | 1 => {
                let selection = match self.selection {
                    Some(selection) if extend && !selection.is_empty() => Selection {
                        anchor: selection.anchor,
                        head: at,
                    },
                    _ => Selection::at(at),
                };
                (selection, Grain::Char)
            }
            2 => {
                let word = self.word_around(at);
                (spanning(&word), Grain::Word(word))
            }
            _ => {
                let text = self.text_around(at.segment);
                (spanning(&text), Grain::Text(text))
            }
        };
        self.selection = Some(selection);
        self.grain = grain;
        self.dragging = true;
        self.last_drag = None;
        refresh(cx);
    }

    /// The pointer moved with the button down: move the head, and past an
    /// edge of the viewport start scrolling it.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging || self.last_drag == Some(position) {
            return;
        }
        self.last_drag = Some(position);
        self.select_to(position, cx);
        self.start_autoscroll(cx);
    }

    /// Starts the autoscroll if a drag is past an edge of the viewport and it
    /// does not run yet.
    fn start_autoscroll(&mut self, cx: &mut Context<Self>) {
        let (Some(viewport), Some(pointer)) = (&self.viewport, self.last_drag) else {
            return;
        };
        let past_edge = edge::step(pointer, viewport.bounds()) != Point::default();
        if !self.dragging || !past_edge || self.autoscroll.is_some() {
            return;
        }
        self.stale_steps = 0;
        self.autoscroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTOSCROLL_TICK).await;
                match this.update(cx, |area, cx| area.autoscroll_step(cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        }));
    }

    /// One step of the autoscroll: the head goes to the text now under the
    /// pointer, then the viewport moves on. `false` once it is over: the
    /// drag ended, the pointer came back inside or the view is at its end.
    fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(viewport), Some(pointer)) = (self.viewport.clone(), self.last_drag) else {
            self.autoscroll = None;
            return false;
        };
        if !self.dragging {
            self.autoscroll = None;
            return false;
        }
        if !self.fresh {
            // The texts are not painted where the last step scrolled to yet.
            self.stale_steps += 1;
            if self.stale_steps > MAX_STALE_STEPS {
                self.autoscroll = None;
                return false;
            }
            return true;
        }
        self.stale_steps = 0;
        self.select_to(pointer, cx);
        let offset = viewport.offset();
        let next = edge::scrolled(
            offset,
            viewport.max_offset(),
            edge::step(pointer, viewport.bounds()),
        );
        if next == offset {
            self.autoscroll = None;
            return false;
        }
        viewport.set_offset(next);
        self.fresh = false;
        refresh(cx);
        true
    }

    /// Moves the head to the text at `position`, or inside the viewport to
    /// the text at its nearest point.
    fn select_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let position = match &self.viewport {
            Some(viewport) => edge::clamp_into(position, viewport.bounds()),
            None => position,
        };
        self.frames.retain(|_, f| f.alive.strong_count() > 0);
        let slots: Vec<Slot> = self
            .frames
            .iter()
            .map(|(index, frame)| Slot {
                index: *index,
                bounds: frame.bounds,
            })
            .collect();
        let Some(hit) = hit::locate(&slots, position) else {
            return;
        };
        let caret = match hit {
            Hit::Inside(index) => self.frames.get(&index).map(|frame| {
                let at = frame
                    .layout
                    .index_for_position(position)
                    .unwrap_or_else(|nearest| nearest);
                Caret::new(index, model::clamp_offset(&frame.text, at))
            }),
            Hit::Start(index) => Some(Caret::new(index, 0)),
            Hit::End(index) => self
                .frames
                .get(&index)
                .map(|frame| Caret::new(index, frame.text.len())),
        };
        let (Some(caret), Some(selection)) = (caret, self.selection) else {
            return;
        };
        let moved = match &self.grain {
            Grain::Char => Selection {
                anchor: selection.anchor,
                head: caret,
            },
            Grain::Word(origin) => grown(origin, caret, &self.word_around(caret)),
            Grain::Text(origin) => grown(origin, caret, &self.text_around(caret.segment)),
        };
        if moved != selection {
            self.selection = Some(moved);
            refresh(cx);
        }
    }

    /// The button went up: a press without a drag selects nothing, and what
    /// a drag selected becomes the PRIMARY selection.
    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.drag_ended();
        if self.selection.is_some_and(|s| s.is_empty()) {
            self.selection = None;
            refresh(cx);
        } else {
            self.share(cx);
        }
    }
}

/// Selections are painted by the texts themselves, so every window repaints.
fn refresh(cx: &mut Context<SelectionArea>) {
    cx.notify();
    cx.refresh_windows();
}

/// A selection of `range`, from its start to its end.
fn spanning(range: &Range<Caret>) -> Selection {
    Selection {
        anchor: range.start,
        head: range.end,
    }
}

/// The selection a drag grows by whole units from `origin` to `head`,
/// inside `unit`; see [`word::grow`].
fn grown(origin: &Range<Caret>, head: Caret, unit: &Range<Caret>) -> Selection {
    let (anchor, head) = word::grow(origin, head, unit);
    Selection { anchor, head }
}

/// Whether a left press extends the live selection instead of clearing it:
/// a single Shift+click on a text of the area that holds it.
fn extends_live(event: &MouseDownEvent, window: &Window, cx: &App) -> bool {
    event.modifiers.shift
        && event.click_count <= 1
        && live_area(cx).is_some_and(|area| {
            let area = area.read(cx);
            area.has_selection() && area.is_hovered(window)
        })
}

/// A text of `area`, selectable with the mouse. `index` is its place in the
/// reading order of the area (a log uses the line number). Font and colour
/// come from the parent style.
pub fn selectable(
    area: &Entity<SelectionArea>,
    index: usize,
    text: impl Into<SharedString>,
) -> SelectableText {
    SelectableText {
        area: area.clone(),
        index,
        text: text.into(),
        colors: Vec::new(),
        joined: false,
    }
}

/// What Ctrl+A then Ctrl+C copies from texts painted in this order; `true`
/// marks a text [joined](SelectableText::joined) to the previous one.
#[cfg(test)]
pub fn copied_text<'a>(texts: impl IntoIterator<Item = (&'a str, bool)>) -> Option<String> {
    let texts: Vec<_> = texts.into_iter().collect();
    let all = model::select_all(texts.iter().enumerate().map(|(i, (t, _))| (i, *t)))?;
    all.extract(texts.iter().enumerate().map(|(i, (t, _))| (i, *t)), |i| {
        texts[i].1
    })
}

pub struct SelectableText {
    area: Entity<SelectionArea>,
    index: usize,
    text: SharedString,
    colors: Vec<(Range<usize>, Hsla)>,
    joined: bool,
}

impl SelectableText {
    /// Marks the text as the continuation of the line of the previous one
    /// (the next index): copying joins them without a line break.
    pub fn joined(mut self) -> Self {
        self.joined = true;
        self
    }

    /// Colours parts of the text (byte ranges on char boundaries); the
    /// rest keeps the parent's colour.
    pub fn runs(mut self, runs: Vec<(Range<usize>, Hsla)>) -> Self {
        self.colors = runs;
        self
    }
}

pub struct PrepaintState {
    hitbox: Hitbox,
}

impl Element for SelectableText {
    type RequestLayoutState = StyledText;
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let selected = self.area.read(cx).range_for(self.index, &self.text);
        let highlights = highlight::merge(&self.text, &self.colors, selected, theme(cx).selection);
        let mut styled = StyledText::new(self.text.clone()).with_highlights(highlights);
        let (layout_id, ()) = styled.request_layout(None, None, window, cx);
        (layout_id, styled)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        styled: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        styled.prepaint(None, None, bounds, &mut (), window, cx);
        PrepaintState {
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        styled: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        styled.paint(None, None, bounds, &mut (), &mut (), window, cx);
        window.set_cursor_style(CursorStyle::IBeam, &state.hitbox);

        let token = Rc::new(());
        let layout = styled.layout().clone();
        self.area.update(cx, |area, _| {
            area.register(
                self.index,
                Frame {
                    alive: Rc::downgrade(&token),
                    bounds,
                    hitbox: state.hitbox.clone(),
                    layout: layout.clone(),
                    text: self.text.clone(),
                    joined: self.joined,
                },
            );
        });
        self.listen(token, layout, state.hitbox.clone(), window);
    }
}

impl SelectableText {
    fn listen(&self, token: Rc<()>, layout: TextLayout, hitbox: Hitbox, window: &mut Window) {
        let area = self.area.clone();
        let index = self.index;
        let text = self.text.clone();
        let alive = token.clone();
        let hitbox_down = hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            let _keep = &alive;
            if event.button != MouseButton::Left {
                return;
            }
            match phase {
                // Before any text takes the press: a click clears the old
                // selection wherever it lands, unless it extends it.
                DispatchPhase::Capture => {
                    if !extends_live(event, window, cx) {
                        clear_live(cx);
                    }
                }
                DispatchPhase::Bubble => {
                    if hitbox_down.is_hovered(window) {
                        let at = layout
                            .index_for_position(event.position)
                            .unwrap_or_else(|nearest| nearest);
                        let at = Caret::new(index, model::clamp_offset(&text, at));
                        let (clicks, extend) = (event.click_count, event.modifiers.shift);
                        area.update(cx, |area, cx| area.press(at, clicks, extend, cx));
                        touch(&area, cx);
                        // A field in focus would keep Ctrl+C and show its
                        // own selection: the new selection takes the focus.
                        window.blur(cx);
                        window.refresh();
                    }
                }
            }
        });

        let area = self.area.clone();
        let hitbox_move = hitbox.clone();
        let alive = token.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            let _keep = &alive;
            if phase != DispatchPhase::Bubble {
                return;
            }
            if hitbox_move.is_hovered(window) {
                touch(&area, cx);
            }
            if event.pressed_button == Some(MouseButton::Left) {
                area.update(cx, |area, cx| area.drag_to(event.position, cx));
            } else {
                area.update(cx, |area, cx| area.finish_drag(cx));
            }
        });

        let area = self.area.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
            let _keep = &token;
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                area.update(cx, |area, cx| area.finish_drag(cx));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::test_support::{click, clicks, digits};
    use gpui::{point, px};

    fn pressed() -> SelectionArea {
        SelectionArea {
            selection: Some(Selection::at(Caret::new(0, 1))),
            dragging: true,
            grain: Grain::Char,
            last_drag: None,
            source: None,
            frames: BTreeMap::new(),
            viewport: None,
            autoscroll: None,
            fresh: false,
            stale_steps: 0,
        }
    }

    #[test]
    fn reset_drops_an_empty_press_and_ends_its_drag() {
        let mut area = pressed();
        assert!(!area.has_selection());
        assert!(area.holds_selection());
        area.reset();
        assert!(!area.holds_selection());
        // Later moves are ignored, so no selection appears.
        assert!(!area.dragging);
    }

    /// Esc is bound by `bind_keys` and handled by a global action, so the
    /// tests go through the key binding, not through `clear_live` directly.
    #[gpui::test]
    fn escape_after_a_press_clears_it(cx: &mut gpui::TestAppContext) {
        cx.update(bind_keys);
        let area = cx.update(SelectionArea::new);
        let window = cx.add_empty_window();
        area.update(window, |area, cx| {
            area.press(Caret::new(0, 1), 1, false, cx)
        });
        assert!(area.read_with(window, |area, _| area.holds_selection()));

        window.simulate_keystrokes("escape");

        assert!(!area.read_with(window, |area, _| area.holds_selection()));
        assert!(!area.read_with(window, |area, _| area.dragging));
    }

    #[gpui::test]
    fn escape_without_a_selection_changes_nothing(cx: &mut gpui::TestAppContext) {
        cx.update(bind_keys);
        let area = cx.update(SelectionArea::new);
        let window = cx.add_empty_window();

        window.simulate_keystrokes("escape");

        assert!(!area.read_with(window, |area, _| area.holds_selection()));
    }

    /// A column of texts of one area; a `true` joins a text to the line of
    /// the one before it.
    struct Texts {
        area: Entity<SelectionArea>,
        texts: Vec<(&'static str, bool)>,
    }

    impl gpui::Render for Texts {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            gpui::div()
                .flex()
                .flex_col()
                .children(
                    self.texts
                        .iter()
                        .enumerate()
                        .map(|(index, (text, joined))| {
                            let text = selectable(&self.area, index, *text);
                            if *joined { text.joined() } else { text }
                        }),
                )
        }
    }

    fn texts<'a>(
        cx: &'a mut gpui::TestAppContext,
        texts: Vec<(&'static str, bool)>,
    ) -> (Entity<SelectionArea>, &'a mut gpui::VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default());
            bind_keys(cx);
        });
        let area = cx.update(SelectionArea::new);
        let view_area = area.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Texts {
            area: view_area,
            texts,
        });
        (area, cx)
    }

    /// A point just right of `offset` in the text with this index.
    fn over(
        area: &Entity<SelectionArea>,
        cx: &mut gpui::VisualTestContext,
        index: usize,
        offset: usize,
    ) -> Point<Pixels> {
        area.read_with(cx, |area, _| {
            let layout = &area.frames[&index].layout;
            let at = layout.position_for_index(offset).expect("a painted offset");
            gpui::point(at.x + gpui::px(1.0), at.y + layout.line_height() / 2.0)
        })
    }

    fn selected(area: &Entity<SelectionArea>, cx: &mut gpui::VisualTestContext) -> Option<String> {
        area.read_with(cx, |area, cx| area.selected_text(cx))
    }

    #[gpui::test]
    fn a_double_click_selects_the_word(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("hello world", false)]);
        let world = over(&area, cx, 0, 8);

        clicks(cx, world, 2);

        assert_eq!(selected(&area, cx).as_deref(), Some("world"));
    }

    #[gpui::test]
    fn a_double_click_selects_a_cyrillic_word(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("Ник или почта", false)]);
        let or = over(&area, cx, 0, 9);

        clicks(cx, or, 2);

        assert_eq!(selected(&area, cx).as_deref(), Some("или"));
    }

    #[gpui::test]
    fn a_triple_click_selects_the_whole_text(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("first", false), ("hello world", false)]);
        let world = over(&area, cx, 1, 8);

        clicks(cx, world, 3);

        assert_eq!(selected(&area, cx).as_deref(), Some("hello world"));
    }

    #[gpui::test]
    fn a_triple_click_takes_the_texts_joined_to_the_line(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(
            cx,
            vec![
                ("Discord: ", false),
                ("наш сервер", true),
                ("next line", false),
            ],
        );
        let link = over(&area, cx, 1, 2);

        clicks(cx, link, 3);
        assert_eq!(selected(&area, cx).as_deref(), Some("Discord: наш сервер"));

        let next = over(&area, cx, 2, 2);
        clicks(cx, next, 3);
        assert_eq!(selected(&area, cx).as_deref(), Some("next line"));
    }

    #[gpui::test]
    fn shift_click_extends_the_selection(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("hello world", false), ("next", false)]);
        let hello = over(&area, cx, 0, 2);
        clicks(cx, hello, 2);
        assert_eq!(selected(&area, cx).as_deref(), Some("hello"));

        let wo = over(&area, cx, 0, 8);
        click(cx, wo, 1, gpui::Modifiers::shift());
        assert_eq!(selected(&area, cx).as_deref(), Some("hello wo"));

        let next = over(&area, cx, 1, 2);
        click(cx, next, 1, gpui::Modifiers::shift());
        assert_eq!(selected(&area, cx).as_deref(), Some("hello world\nne"));

        // A plain click still clears it.
        click(cx, wo, 1, gpui::Modifiers::none());
        assert_eq!(selected(&area, cx), None);
    }

    #[gpui::test]
    fn shift_click_without_a_selection_selects_nothing(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("hello world", false)]);
        let wo = over(&area, cx, 0, 8);

        click(cx, wo, 1, gpui::Modifiers::shift());

        assert_eq!(selected(&area, cx), None);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[gpui::test]
    fn a_selection_becomes_the_primary_selection(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("hello world", false), ("next", false)]);
        let primary =
            |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.read_from_primary()?.text());
        let world = over(&area, cx, 0, 8);

        clicks(cx, world, 2);
        assert_eq!(primary(cx).as_deref(), Some("world"));

        area.update(cx, |area, cx| area.select_all(cx));
        assert_eq!(primary(cx).as_deref(), Some("hello world\nnext"));
    }

    /// Runs the autoscroll for `steps` of its ticks.
    fn tick(cx: &mut gpui::VisualTestContext, steps: u32) {
        for _ in 0..steps {
            cx.executor().advance_clock(AUTOSCROLL_TICK);
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn a_drag_past_the_right_edge_scrolls_right_and_selects_on(cx: &mut gpui::TestAppContext) {
        use crate::text::test_support::ScrolledLines;
        let (view, cx) = ScrolledLines::open(cx, digits(3, 300));
        let area = view.read_with(cx, |view, _| view.area.clone());
        let bounds = view.read_with(cx, |view, _| view.view_bounds());
        let start = over(&area, cx, 0, 0);
        let none = gpui::Modifiers::none();
        let past = point(bounds.right() + px(40.0), start.y);

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(past, MouseButton::Left, none);
        // Up to the edge: what is on screen, not the text hidden past it.
        let first = selected(&area, cx).expect("a selection").len();
        let on_screen = area.read_with(cx, |area, _| {
            let layout = &area.frames[&0].layout;
            layout
                .index_for_position(point(bounds.right(), start.y))
                .unwrap_or_else(|nearest| nearest)
        });
        assert_eq!(first, on_screen);

        tick(cx, 10);
        let offset = view.read_with(cx, |view, _| view.offset());
        assert!(offset.x < px(0.0), "scrolled right: {offset:?}");
        assert_eq!(offset.y, px(0.0));
        let second = selected(&area, cx).expect("a selection").len();
        assert!(second > first, "{second} grows past {first}");

        // Held there, it runs to the end of the line.
        tick(cx, 400);
        let max = view.read_with(cx, |view, _| view.max_offset());
        assert_eq!(view.read_with(cx, |view, _| view.offset()).x, -max.x);
        assert_eq!(selected(&area, cx).map(|text| text.len()), Some(300));

        cx.simulate_mouse_up(past, MouseButton::Left, none);
        assert!(area.read_with(cx, |area, _| area.autoscroll.is_none()));
    }

    #[gpui::test]
    fn a_drag_below_the_view_scrolls_down_until_the_button_goes_up(cx: &mut gpui::TestAppContext) {
        use crate::text::test_support::ScrolledLines;
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let area = view.read_with(cx, |view, _| view.area.clone());
        let bounds = view.read_with(cx, |view, _| view.view_bounds());
        let start = over(&area, cx, 0, 0);
        let none = gpui::Modifiers::none();
        let below = point(start.x, bounds.bottom() + px(20.0));

        // The view has no source of all its lines: only the head tells how
        // far the selection reaches.
        let head = |cx: &mut gpui::VisualTestContext| {
            area.read_with(cx, |area, _| area.selection.map(|s| s.head.segment))
        };
        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(below, MouseButton::Left, none);
        let first = head(cx).expect("a selection");
        tick(cx, 10);
        let scrolled = view.read_with(cx, |view, _| view.offset());
        assert!(scrolled.y < px(0.0), "scrolled down: {scrolled:?}");
        let second = head(cx).expect("a selection");
        assert!(second > first, "line {second} is past line {first}");

        cx.simulate_mouse_up(below, MouseButton::Left, none);
        tick(cx, 10);
        assert_eq!(view.read_with(cx, |view, _| view.offset()), scrolled);
    }

    #[gpui::test]
    fn back_inside_the_view_the_autoscroll_stops(cx: &mut gpui::TestAppContext) {
        use crate::text::test_support::ScrolledLines;
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let area = view.read_with(cx, |view, _| view.area.clone());
        let bounds = view.read_with(cx, |view, _| view.view_bounds());
        let start = over(&area, cx, 0, 0);
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(
            point(start.x, bounds.bottom() + px(20.0)),
            MouseButton::Left,
            none,
        );
        tick(cx, 5);
        cx.simulate_mouse_move(
            point(start.x, bounds.bottom() - px(20.0)),
            MouseButton::Left,
            none,
        );
        tick(cx, 1);
        let stopped = view.read_with(cx, |view, _| view.offset());
        tick(cx, 10);
        assert_eq!(view.read_with(cx, |view, _| view.offset()), stopped);
        assert!(area.read_with(cx, |area, _| area.autoscroll.is_none()));
        assert!(area.read_with(cx, |area, _| area.is_dragging()));
    }

    #[gpui::test]
    fn a_drag_held_past_the_end_scrolls_on_when_the_log_grows(cx: &mut gpui::TestAppContext) {
        use crate::text::test_support::ScrolledLines;
        let (view, cx) = ScrolledLines::open(cx, digits(30, 5));
        let area = view.read_with(cx, |view, _| view.area.clone());
        let bounds = view.read_with(cx, |view, _| view.view_bounds());
        let start = over(&area, cx, 0, 0);
        let none = gpui::Modifiers::none();
        let below = point(start.x, bounds.bottom() + px(20.0));

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(below, MouseButton::Left, none);
        tick(cx, 200);
        let end = view.read_with(cx, |view, _| view.offset());
        assert_eq!(end.y, -view.read_with(cx, |view, _| view.max_offset()).y);
        assert!(area.read_with(cx, |area, _| area.autoscroll.is_none()));

        view.update(cx, |view, cx| {
            view.set_lines(digits(60, 5));
            cx.notify();
        });
        area.update(cx, |area, cx| area.resume_autoscroll(cx));
        tick(cx, 200);

        let grown = view.read_with(cx, |view, _| view.offset());
        assert!(grown.y < end.y, "{grown:?} scrolled past {end:?}");
        let head = area.read_with(cx, |area, _| area.selection.map(|s| s.head.segment));
        assert_eq!(head, Some(59));
    }

    #[gpui::test]
    fn the_autoscroll_stops_when_nothing_is_painted(cx: &mut gpui::TestAppContext) {
        use crate::text::test_support::ScrolledLines;
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let area = view.read_with(cx, |view, _| view.area.clone());
        let bounds = view.read_with(cx, |view, _| view.view_bounds());
        let start = over(&area, cx, 0, 0);
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(
            point(start.x, bounds.bottom() + px(20.0)),
            MouseButton::Left,
            none,
        );
        // In one update no frame is drawn, as in a window that stopped drawing.
        area.update(cx, |area, cx| {
            area.fresh = false;
            for _ in 0..MAX_STALE_STEPS {
                assert!(area.autoscroll_step(cx));
            }
            assert!(!area.autoscroll_step(cx));
            assert!(area.autoscroll.is_none());
        });

        // The next move starts it again.
        cx.simulate_mouse_move(
            point(start.x, bounds.bottom() + px(30.0)),
            MouseButton::Left,
            none,
        );
        assert!(area.read_with(cx, |area, _| area.autoscroll.is_some()));
    }

    #[gpui::test]
    fn a_drag_without_a_viewport_never_scrolls(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("hello world", false)]);
        let start = over(&area, cx, 0, 0);
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(point(px(5000.0), start.y), MouseButton::Left, none);

        assert_eq!(selected(&area, cx).as_deref(), Some("hello world"));
        assert!(area.read_with(cx, |area, _| area.autoscroll.is_none()));
    }

    #[gpui::test]
    fn a_drag_after_a_double_click_grows_by_whole_words(cx: &mut gpui::TestAppContext) {
        let (area, cx) = texts(cx, vec![("one two three", false)]);
        let two = over(&area, cx, 0, 5);
        let thr = over(&area, cx, 0, 10);
        let on = over(&area, cx, 0, 1);
        clicks(cx, two, 1);
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: two,
            modifiers: gpui::Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });

        cx.simulate_mouse_move(thr, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(selected(&area, cx).as_deref(), Some("two three"));
        cx.simulate_mouse_move(on, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(selected(&area, cx).as_deref(), Some("one two"));

        cx.simulate_mouse_up(on, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(selected(&area, cx).as_deref(), Some("one two"));
    }
}
