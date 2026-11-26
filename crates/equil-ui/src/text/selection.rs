//! Selectable text: one selection at a time across the texts of a view,
//! made with the mouse, copied with Ctrl+C (Cmd on macOS), selected whole
//! with Ctrl+A and cleared with Esc or a click elsewhere. Controls never
//! start a selection: only `selectable` texts do.
//!
//! A view owns one [`SelectionArea`]; each text in it is a [`selectable`]
//! with its reading-order index. The range logic lives in `model`, the
//! mouse hit-testing in `hit` and the highlight merging in `highlight`.

mod highlight;
mod hit;
mod model;

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::{Rc, Weak};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Element,
    ElementId, Entity, EntityId, Global, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText, TextLayout, WeakEntity,
    Window, actions,
};

use self::hit::{Hit, Slot};
use self::model::{Caret, Selection};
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
    layout: TextLayout,
    text: SharedString,
    /// Continues the line of the text before it: no line break is copied
    /// between them.
    joined: bool,
}

/// The selection state of one view: card, dialog, modal, content pane or log.
pub struct SelectionArea {
    selection: Option<Selection>,
    dragging: bool,
    last_drag: Option<Point<Pixels>>,
    source: Option<Source>,
    frames: BTreeMap<usize, Frame>,
}

/// More frames than this are pruned of dead ones on registration.
const PRUNE_ABOVE: usize = 512;

impl SelectionArea {
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self {
            selection: None,
            dragging: false,
            last_drag: None,
            source: None,
            frames: BTreeMap::new(),
        })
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
        self.last_drag = None;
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
        self.frames
            .get(&index)
            .is_some_and(|frame| frame.alive.strong_count() > 0 && frame.joined)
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
    }

    /// A left press on a text: the anchor of a new selection.
    fn begin(&mut self, index: usize, offset: usize, cx: &mut Context<Self>) {
        claim(cx.weak_entity(), cx.entity_id(), cx);
        self.selection = Some(Selection::at(Caret::new(index, offset)));
        self.dragging = true;
        self.last_drag = None;
        refresh(cx);
    }

    /// The pointer moved with the button down: move the head.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging || self.last_drag == Some(position) {
            return;
        }
        self.last_drag = Some(position);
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
        if let (Some(caret), Some(selection)) = (caret, self.selection.as_mut())
            && selection.head != caret
        {
            selection.head = caret;
            refresh(cx);
        }
    }

    /// The button went up: a press without a drag selects nothing.
    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        self.drag_ended();
        if self.selection.is_some_and(|s| s.is_empty()) {
            self.selection = None;
            refresh(cx);
        }
    }
}

/// Selections are painted by the texts themselves, so every window repaints.
fn refresh(cx: &mut Context<SelectionArea>) {
    cx.notify();
    cx.refresh_windows();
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

impl IntoElement for SelectableText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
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
                // selection wherever it lands.
                DispatchPhase::Capture => clear_live(cx),
                DispatchPhase::Bubble => {
                    if hitbox_down.is_hovered(window) {
                        let at = layout
                            .index_for_position(event.position)
                            .unwrap_or_else(|nearest| nearest);
                        let at = model::clamp_offset(&text, at);
                        area.update(cx, |area, cx| area.begin(index, at, cx));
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

    fn pressed() -> SelectionArea {
        SelectionArea {
            selection: Some(Selection::at(Caret::new(0, 1))),
            dragging: true,
            last_drag: None,
            source: None,
            frames: BTreeMap::new(),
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
        area.update(window, |area, cx| area.begin(0, 1, cx));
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
}
