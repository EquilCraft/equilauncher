//! A single-line text input for the server-driven login steps, the
//! two-factor code and the demo's backend URL. The editing rules live in
//! [`model`]; this file is the GPUI side: keys, mouse, IME and drawing.
//! Based on gpui's `examples/input.rs` (Apache-2.0).

pub mod model;

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, DispatchPhase, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, KeyBinding, KeyBindingContextPredicate, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill, point,
    prelude::*, px, relative, size,
};

use crate::text::primary;
use crate::theme::{TypeStyle, size as sz, theme};
use model::{CopyOutcome, InputModel};

actions!(
    equil_text_input,
    [
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Submit,
        FocusNext,
        FocusPrev,
    ]
);

/// The key context of every input; its bindings win over global ones, so
/// Ctrl+A and Ctrl+C act on the field's own text (GUI design §3.9).
const KEY_CONTEXT: &str = "TextInput";

/// Width of the caret.
const CARET_W: Pixels = px(1.0);
/// Inner padding at both sides of the text.
const PAD_X: Pixels = px(10.0);
/// Opacity of a disabled field.
const DISABLED_OPACITY: f32 = 0.5;
/// Size and line height of the two-factor code (§3.4: mono 20).
const CODE_TEXT: Pixels = px(20.0);
const CODE_LINE: Pixels = px(28.0);

/// Registers the keys of every input. Call once at start-up.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    // Words: Alt (Option) on macOS, Ctrl elsewhere, as in the platform's own
    // fields.
    let word = |mac: &'static str, other: &'static str| {
        if cfg!(target_os = "macos") {
            mac
        } else {
            other
        }
    };
    cx.bind_keys([
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new(word("alt-left", "ctrl-left"), WordLeft, ctx),
        KeyBinding::new(word("alt-right", "ctrl-right"), WordRight, ctx),
        KeyBinding::new(
            word("alt-shift-left", "ctrl-shift-left"),
            SelectWordLeft,
            ctx,
        ),
        KeyBinding::new(
            word("alt-shift-right", "ctrl-shift-right"),
            SelectWordRight,
            ctx,
        ),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new(word("alt-backspace", "ctrl-backspace"), DeleteWordLeft, ctx),
        KeyBinding::new(word("alt-delete", "ctrl-delete"), DeleteWordRight, ctx),
        KeyBinding::new("enter", Submit, ctx),
        KeyBinding::new("tab", FocusNext, ctx),
        KeyBinding::new("shift-tab", FocusPrev, ctx),
    ]);
    // `secondary-` (Ctrl, or Cmd on macOS) is resolved by `load`; `new` would
    // panic on it.
    let context = match KeyBindingContextPredicate::parse(KEY_CONTEXT) {
        Ok(context) => Rc::new(context),
        Err(error) => {
            tracing::error!("input key context {KEY_CONTEXT}: {error}");
            return;
        }
    };
    let bindings: [(&str, Box<dyn gpui::Action>); 4] = [
        ("secondary-a", Box::new(SelectAll)),
        ("secondary-c", Box::new(Copy)),
        ("secondary-x", Box::new(Cut)),
        ("secondary-v", Box::new(Paste)),
    ];
    for (keys, action) in bindings {
        match KeyBinding::load(keys, action, Some(Rc::clone(&context)), false, None, cx) {
            Ok(binding) => cx.bind_keys([binding]),
            Err(error) => tracing::error!("input key binding {keys}: {error}"),
        }
    }
}

/// What the field is for; it sets the look and the clipboard rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// A login name or any other plain field.
    Text,
    /// Drawn as bullets; never copied or cut.
    Password,
    /// The two-factor code: taller, mono 20.
    Code,
    /// A small mono field, like the demo's backend URL.
    Mono,
}

impl InputKind {
    fn height(self) -> Pixels {
        match self {
            Self::Code => sz::CODE_FIELD_H,
            _ => sz::INPUT_H,
        }
    }
}

/// Events of a `TextInput`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// The text changed, by the user or by `set_text`/`clear`.
    Changed,
    /// Enter was pressed in an enabled field.
    Submit,
}

pub struct TextInput {
    kind: InputKind,
    model: InputModel,
    disabled: bool,
    focus_handle: FocusHandle,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled to the left to keep the caret in view.
    scroll_x: Pixels,
    /// The drag of the left button pressed on the field, until it goes up.
    drag: Option<Drag>,
}

/// How a drag grows the selection of the press that began it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Drag {
    /// After a single click: char by char.
    Chars,
    /// After a double click: by whole words, from the word it selected.
    Words(Range<usize>),
    /// After three or more clicks: everything stays selected.
    All,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    /// Make one with `cx.new(|cx| TextInput::new(kind, cx))`.
    pub fn new(kind: InputKind, cx: &mut Context<Self>) -> Self {
        Self {
            kind,
            model: InputModel::new(kind == InputKind::Password),
            disabled: false,
            focus_handle: cx.focus_handle().tab_stop(true),
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.0),
            drag: None,
        }
    }

    pub fn text(&self) -> &str {
        self.model.text()
    }

    /// Replaces the text (line breaks are dropped). Emits `Changed` if it
    /// differs from the old one.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let changed = self.model.set_text(text);
        self.scroll_x = px(0.0);
        cx.notify();
        if changed {
            cx.emit(InputEvent::Changed);
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }

    /// A disabled field takes no edits, no Enter and no clicks, is dimmed
    /// and has no caret.
    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled != disabled {
            self.disabled = disabled;
            self.drag = None;
            cx.notify();
        }
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    // ---- actions ----

    /// Moves the caret or the selection; never changes the text.
    fn navigate(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut InputModel),
    ) {
        f(&mut self.model);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    /// Grows or moves the selection from the keyboard, and offers what it
    /// selects as the PRIMARY selection.
    fn select(&mut self, window: &Window, cx: &mut Context<Self>, f: impl FnOnce(&mut InputModel)) {
        self.navigate(window, cx, f);
        self.share_selection(cx);
    }

    /// Offers the selected text as the PRIMARY selection, where there is
    /// one. A password never: `copy` gives nothing for it.
    fn share_selection(&self, cx: &App) {
        if let Some(text) = self.model.copy() {
            primary::write(text, cx);
        }
    }

    /// Edits the text unless the field is disabled.
    fn edit(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut InputModel) -> bool,
    ) {
        if self.disabled {
            return;
        }
        let changed = f(&mut self.model);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
        if changed {
            cx.emit(InputEvent::Changed);
        }
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |m| m.left(false));
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |m| m.right(false));
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select(window, cx, |m| m.left(true));
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select(window, cx, |m| m.right(true));
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |m| m.word_left(false));
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |m| m.word_right(false));
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(window, cx, |m| m.word_left(true));
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(window, cx, |m| m.word_right(true));
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |m| m.home(false));
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(window, cx, |m| m.end(false));
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select(window, cx, |m| m.home(true));
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select(window, cx, |m| m.end(true));
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.select(window, cx, InputModel::select_all);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, InputModel::backspace);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, InputModel::delete);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, InputModel::delete_word_left);
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, InputModel::delete_word_right);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(window, cx, |m| m.insert(&text));
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        match self.model.copy_outcome() {
            CopyOutcome::Text(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            // The key goes on to the selectable texts' Ctrl+C.
            CopyOutcome::Pass => cx.propagate(),
            CopyOutcome::Withheld => {}
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let mut cut = None;
        self.edit(window, cx, |m| {
            cut = m.cut();
            cut.is_some()
        });
        if let Some(text) = cut {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if !self.disabled {
            cx.emit(InputEvent::Submit);
        }
    }

    /// Tab and Shift+Tab move between the fields and never type into one.
    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        window.focus_next(cx);
    }

    fn focus_prev(&mut self, _: &FocusPrev, window: &mut Window, cx: &mut Context<Self>) {
        window.focus_prev(cx);
    }

    // ---- mouse ----

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if self.model.text().is_empty() {
            return 0;
        }
        let x = position.x - bounds.left() + self.scroll_x;
        self.model.from_display_offset(line.closest_index_for_x(x))
    }

    /// A press of any button on a disabled field: GPUI would focus it next,
    /// so the press keeps the focus where it is.
    fn on_any_mouse_down(
        &mut self,
        _: &MouseDownEvent,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        if self.disabled {
            window.prevent_default();
        }
    }

    /// A left press: one click puts the caret (Shift extends the
    /// selection), two select the word under the pointer, three or more the
    /// whole field.
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let index = self.index_for_mouse_position(event.position);
        let mut drag = Drag::Chars;
        self.navigate(window, cx, |m| match event.click_count {
            0 | 1 => m.move_to(index, event.modifiers.shift),
            2 => drag = Drag::Words(m.select_word(index)),
            _ => {
                m.select_all();
                drag = Drag::All;
            }
        });
        self.drag = Some(drag);
    }

    /// The end of a press on the field: what it selected becomes the PRIMARY
    /// selection.
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.share_selection(cx);
        }
    }

    /// A middle click pastes the PRIMARY selection at the pointer, on Linux
    /// and FreeBSD.
    fn on_middle_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let Some(text) = primary::read(cx) else {
            return;
        };
        let index = self.index_for_mouse_position(event.position);
        self.edit(window, cx, |m| {
            m.move_to(index, false);
            m.insert(&text)
        });
    }

    /// Any move in the window while the left button pressed on the field is
    /// down, also outside the field: the field scrolls after the caret.
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.clone() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The button went up where the window did not see it.
            self.drag = None;
            return;
        }
        let index = self.index_for_mouse_position(event.position);
        match drag {
            Drag::Chars => self.navigate(window, cx, |m| m.move_to(index, true)),
            Drag::Words(origin) => self.navigate(window, cx, |m| m.select_words_to(&origin, index)),
            Drag::All => {}
        }
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.model.range_from_utf16(&range_utf16);
        actual_range.replace(self.model.range_to_utf16(&range));
        Some(self.model.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self.disabled && !ignore_disabled_input {
            return None;
        }
        Some(UTF16Selection {
            range: self.model.range_to_utf16(&self.model.selection()),
            reversed: self.model.is_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.model
            .marked()
            .map(|range| self.model.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.unmark();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |m| m.replace_utf16(range_utf16, new_text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |m| {
            m.replace_and_mark_utf16(range_utf16, new_text, new_selected_range_utf16)
        });
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.model.display().as_ref() {
            return None;
        }
        let range = self.model.range_from_utf16(&range_utf16);
        let from = last_layout.x_for_index(self.model.to_display_offset(range.start));
        let to = last_layout.x_for_index(self.model.to_display_offset(range.end));
        Some(Bounds::from_corners(
            point(bounds.left() + from - self.scroll_x, bounds.top()),
            point(bounds.left() + to - self.scroll_x, bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.model.display().as_ref() {
            return None;
        }
        let display = last_layout.closest_index_for_x(line_point.x + self.scroll_x);
        Some(
            self.model
                .offset_to_utf16(self.model.from_display_offset(display)),
        )
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *theme(cx);
        let focused = self.focus_handle.is_focused(window);
        let field = div()
            .flex()
            .items_center()
            .w_full()
            .h(self.kind.height())
            .px(PAD_X)
            .rounded(sz::RADIUS_MD)
            .bg(t.surface)
            .border_1()
            .border_color(if focused && !self.disabled {
                t.gold
            } else {
                t.line
            })
            .text_color(t.text)
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(if self.disabled {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_prev))
            .on_any_mouse_down(cx.listener(Self::on_any_mouse_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up));
        let field = match self.kind {
            InputKind::Text | InputKind::Password => field.text_body(),
            InputKind::Mono => field.text_mono(),
            InputKind::Code => field
                .text_mono()
                .text_size(CODE_TEXT)
                .line_height(CODE_LINE),
        };
        let field = if self.disabled {
            field.opacity(DISABLED_OPACITY)
        } else {
            field
        };
        field.child(div().w_full().child(TextElement { input: cx.entity() }))
    }
}

/// Draws the text, the selection and the caret, and hands the input its
/// layout for mouse and IME positions.
struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: ShapedLine,
    scroll_x: Pixels,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let model = &input.model;
        let display: SharedString = model.display().into_owned().into();
        let style = window.text_style();
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match model.marked() {
            Some(marked) => {
                let start = model.to_display_offset(marked.start);
                let end = model.to_display_offset(marked.end);
                [
                    TextRun {
                        len: start,
                        ..run.clone()
                    },
                    TextRun {
                        len: end - start,
                        underline: Some(UnderlineStyle {
                            color: Some(run.color),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..run.clone()
                    },
                    TextRun {
                        len: display.len() - end,
                        ..run
                    },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect()
            }
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &runs, None);

        let selection = model.selection();
        let caret_x = line.x_for_index(model.to_display_offset(model.cursor()));
        // Keep the caret in view; never scroll past the end of the text.
        let width = bounds.size.width;
        let max_scroll = (line.width + CARET_W - width).max(px(0.0));
        let mut scroll_x = input.scroll_x.clamp(px(0.0), max_scroll);
        if caret_x + CARET_W - scroll_x > width {
            scroll_x = caret_x + CARET_W - width;
        }
        if caret_x < scroll_x {
            scroll_x = caret_x;
        }

        let t = theme(cx);
        let (selection, caret) = if selection.is_empty() {
            let caret = (!input.disabled).then(|| {
                fill(
                    Bounds::new(
                        point(bounds.left() + caret_x - scroll_x, bounds.top()),
                        size(CARET_W, bounds.size.height),
                    ),
                    t.text,
                )
            });
            (None, caret)
        } else {
            let from = line.x_for_index(model.to_display_offset(selection.start));
            let to = line.x_for_index(model.to_display_offset(selection.end));
            let quad = fill(
                Bounds::from_corners(
                    point(bounds.left() + from - scroll_x, bounds.top()),
                    point(bounds.left() + to - scroll_x, bounds.bottom()),
                ),
                t.selection,
            );
            (Some(quad), None)
        };
        PrepaintState {
            line,
            scroll_x,
            caret,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        // A drag goes on when the pointer leaves the field, so the window,
        // not the field, reports the moves.
        let input = self.input.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && input.read(cx).drag.is_some() {
                input.update(cx, |input, cx| input.on_mouse_move(event, window, cx));
            }
        });
        let focused = focus_handle.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // Only the focused field shows a selection, so it never shows
            // beside the one of a selectable text.
            if let Some(selection) = prepaint.selection.take()
                && focused
            {
                window.paint_quad(selection);
            }
            let origin = point(bounds.left() - prepaint.scroll_x, bounds.top());
            if let Err(err) = prepaint.line.paint(
                origin,
                window.line_height(),
                TextAlign::Left,
                None,
                window,
                cx,
            ) {
                // The text is never logged: it may be a password.
                tracing::warn!("cannot paint a text input: {err}");
            }
            if focused && let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });

        let line = prepaint.line.clone();
        let scroll_x = prepaint.scroll_x;
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::text::test_support::clicks;
    use crate::theme::Theme;

    /// A narrow field in a wide window.
    struct Host {
        input: Entity<TextInput>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.0)).child(self.input.clone())
        }
    }

    fn field<'a>(
        cx: &'a mut TestAppContext,
        kind: InputKind,
        text: &str,
    ) -> (Entity<TextInput>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Theme::default());
            bind_keys(cx);
        });
        let input = cx.new(|cx| {
            let mut input = TextInput::new(kind, cx);
            input.model.set_text(text);
            input
        });
        let host_input = input.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Host { input: host_input });
        (input, cx)
    }

    /// A point just right of `offset`, on the field's line.
    fn over(input: &Entity<TextInput>, cx: &mut VisualTestContext, offset: usize) -> Point<Pixels> {
        input.read_with(cx, |input, _| {
            let bounds = input.last_bounds.expect("a painted field");
            let line = input.last_layout.as_ref().expect("a painted field");
            let x = line.x_for_index(input.model.to_display_offset(offset));
            point(
                bounds.left() + x - input.scroll_x + px(1.0),
                bounds.center().y,
            )
        })
    }

    fn selection(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> Range<usize> {
        input.read_with(cx, |input, _| input.model.selection())
    }

    fn text(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> String {
        input.read_with(cx, |input, _| input.text().to_owned())
    }

    fn focus(input: &Entity<TextInput>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            let handle = input.read(cx).focus_handle.clone();
            window.focus(&handle, cx);
        });
    }

    /// `keys` with the modifier of word motion here: Alt on macOS, else
    /// Ctrl.
    fn word_keys(keys: &str) -> String {
        let modifier = if cfg!(target_os = "macos") {
            "alt"
        } else {
            "ctrl"
        };
        format!("{modifier}-{keys}")
    }

    #[gpui::test]
    fn a_double_click_selects_the_word(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "hello world");
        let world = over(&input, cx, 8);

        clicks(cx, world, 2);

        assert_eq!(selection(&input, cx), 6..11);
    }

    #[gpui::test]
    fn a_triple_click_selects_the_whole_field(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "hello world");
        let world = over(&input, cx, 8);

        clicks(cx, world, 3);

        assert_eq!(selection(&input, cx), 0..11);
    }

    #[gpui::test]
    fn a_double_click_in_a_password_selects_it_all(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Password, "my secret pass");
        let secret = over(&input, cx, 5);

        clicks(cx, secret, 2);

        assert_eq!(selection(&input, cx), 0..14);
    }

    #[gpui::test]
    fn word_keys_move_select_and_delete_by_words(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "Ник или почта");
        focus(&input, cx);

        cx.simulate_keystrokes(&word_keys("left"));
        assert_eq!(selection(&input, cx), 14..14);
        cx.simulate_keystrokes(&word_keys("shift-left"));
        assert_eq!(selection(&input, cx), 7..14);
        cx.simulate_keystrokes(&word_keys("right"));
        assert_eq!(selection(&input, cx), 13..13);
        cx.simulate_keystrokes(&word_keys("shift-right"));
        assert_eq!(selection(&input, cx), 13..24);

        cx.simulate_keystrokes(&word_keys("left"));
        cx.simulate_keystrokes(&word_keys("left"));
        cx.simulate_keystrokes(&word_keys("backspace"));
        assert_eq!(text(&input, cx), "или почта");
        cx.simulate_keystrokes(&word_keys("delete"));
        assert_eq!(text(&input, cx), " почта");
    }

    #[gpui::test]
    fn word_keys_take_a_password_as_one_word(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Password, "my secret pass");
        focus(&input, cx);

        cx.simulate_keystrokes(&word_keys("left"));
        assert_eq!(selection(&input, cx), 0..0);
        cx.simulate_keystrokes(&word_keys("shift-right"));
        assert_eq!(selection(&input, cx), 0..14);
        cx.simulate_keystrokes("left");
        cx.simulate_keystrokes(&word_keys("delete"));
        assert_eq!(text(&input, cx), "");
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn primary(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| cx.read_from_primary().and_then(|item| item.text()))
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[gpui::test]
    fn a_selection_becomes_the_primary_selection(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "hello world");
        let world = over(&input, cx, 8);

        clicks(cx, world, 2);
        assert_eq!(primary(cx).as_deref(), Some("world"));

        focus(&input, cx);
        cx.simulate_keystrokes("shift-home");
        assert_eq!(primary(cx).as_deref(), Some("hello "));
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[gpui::test]
    fn a_password_never_reaches_the_primary_selection(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Password, "my secret pass");
        let secret = over(&input, cx, 5);

        clicks(cx, secret, 2);
        assert_eq!(selection(&input, cx), 0..14);
        focus(&input, cx);
        cx.simulate_keystrokes("shift-home");
        cx.simulate_keystrokes(&word_keys("shift-right"));

        assert_eq!(primary(cx), None);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[gpui::test]
    fn a_middle_click_pastes_the_primary_selection_at_the_pointer(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "hello world");
        cx.update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("big ".to_owned())));
        let at = over(&input, cx, 6);

        cx.simulate_mouse_down(at, MouseButton::Middle, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Middle, gpui::Modifiers::none());

        assert_eq!(text(&input, cx), "hello big world");
        assert_eq!(selection(&input, cx), 10..10);
    }

    fn is_focused(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| input.read(cx).focus_handle.is_focused(window))
    }

    #[gpui::test]
    fn a_disabled_field_takes_no_focus_and_no_caret_from_a_click(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "hello world");
        input.update(cx, |input, cx| input.set_disabled(true, cx));
        let at = over(&input, cx, 2);

        clicks(cx, at, 2);
        cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::none());

        assert!(!is_focused(&input, cx));
        assert_eq!(selection(&input, cx), 11..11);

        input.update(cx, |input, cx| input.set_disabled(false, cx));
        clicks(cx, at, 1);
        assert!(is_focused(&input, cx));
        assert_eq!(selection(&input, cx), 2..2);
    }

    #[gpui::test]
    fn a_drag_past_the_edge_keeps_selecting_and_scrolls(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, &"hello world ".repeat(10));
        input.update(cx, |input, cx| {
            input.model.home(false);
            cx.notify();
        });
        let start = over(&input, cx, 0);
        let (right, edge) = input.read_with(cx, |input, _| {
            let bounds = input.last_bounds.expect("a painted field");
            (
                bounds.right(),
                input.index_for_mouse_position(point(bounds.right(), bounds.center().y)),
            )
        });
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(point(right + px(100.0), start.y), MouseButton::Left, none);
        let first = selection(&input, cx);
        assert_eq!(first.start, 0);
        assert!(first.end > edge, "{first:?} ends past {edge}");
        assert!(input.read_with(cx, |input, _| input.scroll_x > px(0.0)));

        cx.simulate_mouse_move(point(right + px(150.0), start.y), MouseButton::Left, none);
        let second = selection(&input, cx);
        assert!(second.end > first.end, "{second:?} grows past {first:?}");

        cx.simulate_mouse_up(point(right + px(150.0), start.y), MouseButton::Left, none);
        cx.simulate_mouse_move(point(right + px(200.0), start.y), None, none);
        assert_eq!(selection(&input, cx), second);
    }

    #[gpui::test]
    fn a_drag_after_a_double_click_grows_by_whole_words(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, InputKind::Text, "one two three");
        let two = over(&input, cx, 5);
        let thr = over(&input, cx, 10);
        clicks(cx, two, 1);
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: two,
            modifiers: gpui::Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });

        cx.simulate_mouse_move(thr, MouseButton::Left, gpui::Modifiers::none());

        assert_eq!(selection(&input, cx), 4..13);
    }
}
