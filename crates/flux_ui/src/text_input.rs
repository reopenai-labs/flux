use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Bounds, BoxShadow, ClipboardItem, ContentMask, Context, DispatchPhase,
    ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, ScrollEvent, ShapedLine, SharedString, Task, TextRun, UTF16Selection,
    UnderlineStyle, Window, anchored, canvas, deferred, div, fill, point, prelude::*, px,
};

use crate::Theme;
use crate::actions::{CopyAction, CutAction, PasteAction, RedoAction, SelectAllAction, UndoAction};

/// Events emitted by [`TextInput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputEvent {
    /// User pressed Enter while the input was focused.
    Submit,
    /// User pressed Escape while the input was focused.
    Cancel,
    /// User pressed Tab to move focus to the next field.
    NextField,
    /// User pressed Shift+Tab to move focus to the previous field.
    PrevField,
    /// User pressed Up while list navigation is enabled.
    MoveUp,
    /// User pressed Down while list navigation is enabled.
    MoveDown,
    /// Input lost focus after being focused.
    Blur,
}

/// Whether a mouse drag that started inside the input is still extending the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionDrag {
    Idle,
    Active,
}

/// Unit used when extending a selection by dragging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionGranularity {
    Character,
    Word,
}

/// How the input decides its horizontal scroll offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScrollMode {
    FollowCursor,
    Manual,
}

/// Caret blink phase while focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaretPhase {
    Visible,
    Hidden,
}

/// Kind of a content edit, used to group consecutive edits into one undo step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Delete,
    Other,
}

/// Snapshot of editable state stored on the undo/redo stacks.
#[derive(Clone)]
struct EditSnapshot {
    value: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
}

/// Window-space geometry of the text content area, recorded during paint.
#[derive(Clone, Copy)]
struct TextGeometry {
    bounds: Bounds<Pixels>,
    scroll_x: f32,
}

/// Key describing the inputs that determine the shaped text layout.
#[derive(Clone)]
struct LayoutCache {
    value: String,
    marked_range: Option<Range<usize>>,
    color: Hsla,
    font_size: Pixels,
}

/// Full-featured single-line text input with macOS IME, selection, copy/cut/paste,
/// undo/redo, `Cmd+A` select-all, right-click context menu, and standard macOS
/// caret/selection shortcuts.
#[allow(clippy::struct_excessive_bools)]
pub struct TextInput {
    focus_handle: FocusHandle,
    value: String,
    placeholder: SharedString,
    /// Active selection in UTF-8 byte offsets (`start..end`). When `start == end`, it is the caret.
    selected_range: Range<usize>,
    /// Whether the caret is at the start (`true`) or end (`false`) of `selected_range`.
    selection_reversed: bool,
    /// Active IME composition range in UTF-8 byte offsets, if any.
    marked_range: Option<Range<usize>>,
    /// Renders flush inside a spreadsheet cell when `true`.
    in_cell: bool,
    /// When `true`, Up/Down emit MoveUp/MoveDown events for combobox navigation.
    emit_up_down: bool,
    /// Horizontal scroll offset (in logical px) so the visible text always follows the caret.
    scroll_x: f32,
    /// Whether scrolling is currently controlled by user scrolling rather than the caret.
    scroll_mode: ScrollMode,
    /// Last measured content-area width (in logical px).
    last_viewport_width: Rc<Cell<f32>>,
    /// Window-space bounds and scroll of the text content area, written during paint.
    text_geometry: Rc<Cell<Option<TextGeometry>>>,
    /// Most recent shaped line for the current value, used for painting and hit-testing.
    text_layout: Option<ShapedLine>,
    /// Cache key for `text_layout` so unchanged content skips reshaping.
    layout_cache: Option<LayoutCache>,
    /// Cached shaped placeholder line so caret blinks do not reshape on empty inputs.
    placeholder_layout: Option<ShapedLine>,
    /// Cache key for `placeholder_layout` (`placeholder`, color, font size).
    placeholder_cache: Option<(SharedString, Hsla, Pixels)>,
    /// Active font size derived from the theme on each render.
    font_size: Pixels,
    /// Tracks an in-progress mouse drag selection started inside this input.
    selection_drag: SelectionDrag,
    /// Whether dragging extends by character or by word.
    selection_granularity: SelectionGranularity,
    /// Word range captured on double-click so dragging extends by whole words.
    word_selection_anchor: Option<Range<usize>>,
    /// Undo history; the most recent snapshot is at the end.
    undo_stack: Vec<EditSnapshot>,
    /// Redo history; the most recent snapshot is at the end.
    redo_stack: Vec<EditSnapshot>,
    /// Kind of the previous edit, used to coalesce typing/deleting into one undo step.
    last_edit_kind: Option<EditKind>,
    /// Current caret blink phase while focused.
    caret_phase: CaretPhase,
    /// Blink timer task while focused.
    caret_blink_task: Option<Task<()>>,
    /// Window-space position of the open right-click context menu, if any.
    context_menu_position: Option<Point<Pixels>>,
    /// Whether this input held focus on the previous render frame.
    was_focused: bool,
    /// Monotonic edit-session generation bumped on external `set_value` resets so
    /// deferred `Blur` events from a previous target are dropped automatically.
    session_id: u64,
    /// Renders transparent/borderless when idle, showing hover fill and focus ring (macOS Inspector style).
    borderless: bool,
    /// Renders completely flush inside a grouped inset card (no own border, fill, or focus ring).
    embedded: bool,
    /// Automatically blurs the input after emitting `Submit` on Enter.
    blur_on_submit: bool,
    /// Optional focus handle to restore focus to on Escape or `blur_on_submit`.
    return_focus: Option<FocusHandle>,
    /// Optional custom font size (in pt, scaled by Theme) for title fields.
    custom_font_size: Option<f32>,
    /// Renders text in semibold weight (for Inspector title fields).
    semibold: bool,
    /// Optional error state highlight border.
    error_highlight: bool,
}

impl TextInput {
    /// Creates a new `TextInput` with the given placeholder text.
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<'_, Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            value: String::new(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            in_cell: false,
            emit_up_down: false,
            scroll_x: 0.0,
            scroll_mode: ScrollMode::FollowCursor,
            last_viewport_width: Rc::new(Cell::new(0.0)),
            text_geometry: Rc::new(Cell::new(None)),
            text_layout: None,
            layout_cache: None,
            placeholder_layout: None,
            placeholder_cache: None,
            font_size: px(13.0),
            selection_drag: SelectionDrag::Idle,
            selection_granularity: SelectionGranularity::Character,
            word_selection_anchor: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_edit_kind: None,
            caret_phase: CaretPhase::Visible,
            caret_blink_task: None,
            context_menu_position: None,
            was_focused: false,
            session_id: 0,
            borderless: false,
            embedded: false,
            blur_on_submit: false,
            return_focus: None,
            custom_font_size: None,
            semibold: false,
            error_highlight: false,
        }
    }

    /// Creates an Inspector-style borderless single-line input (transparent when idle,
    /// hover fill on pointer hover, accent ring when focused).
    pub fn new_borderless(
        placeholder: impl Into<SharedString>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let mut input = Self::new(placeholder, cx);
        input.borderless = true;
        input
    }

    /// Creates an Inspector-style borderless title input (15px semibold).
    pub fn new_title(placeholder: impl Into<SharedString>, cx: &mut Context<'_, Self>) -> Self {
        let mut input = Self::new(placeholder, cx);
        input.borderless = true;
        input.custom_font_size = Some(15.0);
        input.semibold = true;
        input
    }

    /// Creates a completely flush input meant to sit inside a grouped inset card.
    pub fn new_embedded(placeholder: impl Into<SharedString>, cx: &mut Context<'_, Self>) -> Self {
        let mut input = Self::new(placeholder, cx);
        input.embedded = true;
        input
    }

    /// Configures the input to blur itself on Enter right after emitting `Submit`.
    pub const fn with_blur_on_submit(mut self) -> Self {
        self.blur_on_submit = true;
        self
    }

    /// Configures a fallback `FocusHandle` (typically the workspace root) that
    /// receives focus when the user presses Escape or submits with `blur_on_submit`.
    pub fn with_return_focus(mut self, handle: FocusHandle) -> Self {
        self.return_focus = Some(handle);
        self
    }

    /// Returns whether this input was focused on its last render frame.
    pub const fn is_focused_cached(&self) -> bool {
        self.was_focused
    }

    /// Sets whether the input should show an error border highlight.
    pub fn set_error_highlight(&mut self, error: bool, cx: &mut Context<'_, Self>) {
        if self.error_highlight != error {
            self.error_highlight = error;
            cx.notify();
        }
    }

    /// Creates a border-flush `TextInput` styled for direct in-cell editing.
    pub fn new_in_cell(placeholder: impl Into<SharedString>, cx: &mut Context<'_, Self>) -> Self {
        let mut input = Self::new(placeholder, cx);
        input.in_cell = true;
        input
    }

    /// Enables emitting MoveUp/MoveDown events for combobox list navigation.
    pub fn set_list_navigation(&mut self, enabled: bool) {
        self.emit_up_down = enabled;
    }

    /// Returns the current text value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Replaces the current text value, placing the caret at the end.
    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<'_, Self>) {
        self.session_id = self.session_id.wrapping_add(1);
        self.value = sanitize_single_line(&value.into());
        let len = self.value.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_x = 0.0;
        self.scroll_mode = ScrollMode::FollowCursor;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_edit_kind = None;
        self.reset_caret_blink();
        cx.notify();
    }

    /// Selects the entire value, e.g. when opening an edit form.
    pub fn select_all_text(&mut self, cx: &mut Context<'_, Self>) {
        self.select_all();
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn reset_caret_blink(&mut self) {
        self.caret_phase = CaretPhase::Visible;
        self.caret_blink_task = None;
    }

    fn follow_cursor_scroll(&mut self) {
        self.scroll_mode = ScrollMode::FollowCursor;
    }

    fn snapshot(&self) -> EditSnapshot {
        EditSnapshot {
            value: self.value.clone(),
            selected_range: self.selected_range.clone(),
            selection_reversed: self.selection_reversed,
        }
    }

    fn record_undo(&mut self, kind: EditKind) {
        let coalesce = !self.undo_stack.is_empty()
            && self.last_edit_kind == Some(kind)
            && kind != EditKind::Other;
        if !coalesce {
            self.undo_stack.push(self.snapshot());
            if self.undo_stack.len() > 256 {
                self.undo_stack.remove(0);
            }
        }
        self.redo_stack.clear();
        self.last_edit_kind = Some(kind);
    }

    fn restore_snapshot(&mut self, snapshot: EditSnapshot) {
        self.value = snapshot.value;
        let len = self.value.len();
        let start = clamp_char_boundary(&self.value, snapshot.selected_range.start.min(len));
        let end = clamp_char_boundary(&self.value, snapshot.selected_range.end.max(start).min(len));
        self.selected_range = start..end;
        self.selection_reversed = snapshot.selection_reversed;
        self.marked_range = None;
        self.follow_cursor_scroll();
        self.reset_caret_blink();
    }

    fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.redo_stack.push(current);
        self.restore_snapshot(previous);
        self.last_edit_kind = None;
        true
    }

    fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.undo_stack.push(current);
        self.restore_snapshot(next);
        self.last_edit_kind = None;
        true
    }

    fn shape_value(&self, window: &mut Window, color: Hsla) -> Option<ShapedLine> {
        if self.value.is_empty() {
            return None;
        }
        let mut font = window.text_style().font();
        if self.semibold {
            font.weight = gpui::FontWeight::SEMIBOLD;
        }
        let base = TextRun {
            len: self.value.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked) = &self.marked_range {
            let start = clamp_char_boundary(&self.value, marked.start);
            let end = clamp_char_boundary(&self.value, marked.end.max(start));
            let mut runs = Vec::with_capacity(3);
            if start > 0 {
                runs.push(TextRun {
                    len: start,
                    ..base.clone()
                });
            }
            if end > start {
                runs.push(TextRun {
                    len: end - start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..base.clone()
                });
            }
            if end < self.value.len() {
                runs.push(TextRun {
                    len: self.value.len() - end,
                    ..base.clone()
                });
            }
            if runs.is_empty() {
                runs.push(base);
            }
            runs
        } else {
            vec![base]
        };
        Some(window.text_system().shape_line(
            self.value.clone().into(),
            self.font_size,
            &runs,
            None,
        ))
    }

    fn shape_placeholder(&self, window: &mut Window, color: Hsla) -> ShapedLine {
        let run = TextRun {
            len: self.placeholder.len(),
            font: window.text_style().font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(self.placeholder.clone(), self.font_size, &[run], None)
    }

    fn ensure_layout(&mut self, window: &mut Window) {
        if self.value.is_empty() {
            self.text_layout = None;
            self.layout_cache = None;
            return;
        }
        let color = window.text_style().color;
        let layout_matches = self.layout_cache.as_ref().is_some_and(|cache| {
            cache.value == self.value
                && cache.marked_range == self.marked_range
                && cache.color == color
                && cache.font_size == self.font_size
        });
        if !layout_matches {
            self.text_layout = self.shape_value(window, color);
            self.layout_cache = Some(LayoutCache {
                value: self.value.clone(),
                marked_range: self.marked_range.clone(),
                color,
                font_size: self.font_size,
            });
        }
    }

    /// Maps a window-space point to a UTF-8 byte offset in `value`.
    fn byte_index_for_point(&self, position: Point<Pixels>) -> Option<usize> {
        let geometry = self.text_geometry.get()?;
        if self.value.is_empty() {
            return Some(0);
        }
        let line = self.text_layout.as_ref()?;
        if position.x < geometry.bounds.left() {
            return Some(0);
        }
        if position.x > geometry.bounds.right() {
            return Some(self.value.len());
        }
        let local_x = position.x - geometry.bounds.left() + px(geometry.scroll_x);
        Some(clamp_char_boundary(
            &self.value,
            line.closest_index_for_x(local_x),
        ))
    }

    /// Maps a window-space mouse position to a byte offset in `value`.
    fn index_for_mouse_position(&mut self, position: Point<Pixels>, window: &mut Window) -> usize {
        if self.value.is_empty() {
            return 0;
        }
        self.ensure_layout(window);
        self.byte_index_for_point(position)
            .unwrap_or_else(|| self.cursor_offset())
    }

    /// Returns the byte range of the word around `offset`, including common in-word punctuation.
    fn word_range_at(&self, offset: usize) -> Range<usize> {
        let len = self.value.len();
        if len == 0 {
            return 0..0;
        }
        let mut idx = clamp_char_boundary(&self.value, offset);
        if idx == len {
            idx = prev_char_boundary(&self.value, idx);
        }
        let Some(ch) = self.value[idx..].chars().next() else {
            return idx..idx;
        };
        let word = is_word_click_char(ch);
        let mut start = idx;
        while start > 0 {
            let prev = prev_char_boundary(&self.value, start);
            let Some(prev_ch) = self.value[prev..start].chars().next() else {
                break;
            };
            if is_word_click_char(prev_ch) != word {
                break;
            }
            start = prev;
        }
        let mut end = next_char_boundary(&self.value, idx);
        while end < len {
            let next = next_char_boundary(&self.value, end);
            let Some(next_ch) = self.value[end..next].chars().next() else {
                break;
            };
            if is_word_click_char(next_ch) != word {
                break;
            }
            end = next;
        }
        start..end
    }

    fn finish_mouse_selection(&mut self) {
        self.selection_drag = SelectionDrag::Idle;
        self.selection_granularity = SelectionGranularity::Character;
        self.word_selection_anchor = None;
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        cx.stop_propagation();
        self.context_menu_position = None;
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_mouse_position(event.position, window);
        self.reset_caret_blink();
        self.follow_cursor_scroll();
        self.last_edit_kind = None;
        self.selection_granularity = SelectionGranularity::Character;
        self.word_selection_anchor = None;
        if event.click_count >= 3 {
            self.select_all();
        } else if event.click_count == 2 {
            let range = self.word_range_at(index);
            self.selected_range = range.clone();
            self.selection_reversed = false;
            self.marked_range = None;
            self.selection_granularity = SelectionGranularity::Word;
            self.word_selection_anchor = Some(range);
        } else if event.modifiers.shift {
            self.move_to(index, true);
        } else {
            self.move_to(index, false);
        }
        self.selection_drag = SelectionDrag::Active;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        cx.stop_propagation();
        self.selection_drag = SelectionDrag::Idle;
        window.focus(&self.focus_handle, cx);
        let index = self.index_for_mouse_position(event.position, window);
        if self.selected_range.is_empty() || !self.selected_range.contains(&index) {
            self.move_to(index, false);
        }
        self.context_menu_position = Some(event.position);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn on_mouse_down_out(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.context_menu_position.take().is_some() {
            cx.notify();
        }
        if !self.focus_handle.is_focused(window) {
            return;
        }
        // Defer focus return until after the current click finishes dispatching so
        // clicking directly from input A to input B does not steal focus back.
        let focus_handle = self.focus_handle.clone();
        let return_focus = self.return_focus.clone();
        window.defer(cx, move |window, cx| {
            if focus_handle.is_focused(window) {
                if let Some(target) = &return_focus {
                    window.focus(target, cx);
                } else {
                    window.blur(cx);
                }
            }
        });
    }

    fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) {
        self.finish_mouse_selection();
    }

    fn on_global_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selection_drag != SelectionDrag::Active {
            return;
        }
        if !event.dragging() {
            self.finish_mouse_selection();
            return;
        }
        let index = self.index_for_mouse_position(event.position, window);
        let previous = self.selected_range.clone();
        let previous_reversed = self.selection_reversed;
        if let (SelectionGranularity::Word, Some(anchor)) = (
            self.selection_granularity,
            self.word_selection_anchor.clone(),
        ) {
            let range = self.word_range_at(index);
            if index < anchor.start {
                self.selected_range = range.start..anchor.end;
                self.selection_reversed = true;
            } else {
                self.selected_range = anchor.start..anchor.end.max(range.end);
                self.selection_reversed = false;
            }
            self.marked_range = None;
            self.follow_cursor_scroll();
            self.last_edit_kind = None;
        } else {
            self.move_to(index, true);
        }
        if self.selected_range != previous || self.selection_reversed != previous_reversed {
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.value.is_empty() {
            return;
        }
        let delta = event.delta.pixel_delta(px(20.0));
        if delta.x == px(0.0) {
            return;
        }
        let Some(line) = self.text_layout.as_ref() else {
            return;
        };
        let inner_w = self.last_viewport_width.get().max(20.0);
        let total_w = f32::from(line.width);
        let max_scroll = (total_w - inner_w + 6.0).max(0.0);
        if max_scroll <= 0.0 {
            return;
        }
        let next = (self.scroll_x - f32::from(delta.x)).clamp(0.0, max_scroll);
        if (next - self.scroll_x).abs() > f32::EPSILON {
            self.scroll_x = next;
            self.scroll_mode = ScrollMode::Manual;
            self.reset_caret_blink();
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn move_to(&mut self, offset: usize, extend_selection: bool) {
        let clamped = clamp_char_boundary(&self.value, offset);
        if extend_selection {
            let anchor = if self.selection_reversed {
                self.selected_range.end
            } else {
                self.selected_range.start
            };
            if clamped < anchor {
                self.selected_range = clamped..anchor;
                self.selection_reversed = true;
            } else {
                self.selected_range = anchor..clamped;
                self.selection_reversed = false;
            }
        } else {
            self.selected_range = clamped..clamped;
            self.selection_reversed = false;
        }
        self.marked_range = None;
        self.follow_cursor_scroll();
        self.last_edit_kind = None;
        self.reset_caret_blink();
    }

    fn select_all(&mut self) {
        self.selected_range = 0..self.value.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.follow_cursor_scroll();
        self.last_edit_kind = None;
        self.reset_caret_blink();
    }

    fn delete_range(&mut self, range: Range<usize>, kind: EditKind) {
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        if start >= end {
            return;
        }
        self.record_undo(kind);
        self.value.replace_range(start..end, "");
        self.selected_range = start..start;
        self.selection_reversed = false;
        self.marked_range = None;
        self.follow_cursor_scroll();
        self.reset_caret_blink();
    }

    fn delete_selection(&mut self, kind: EditKind) -> bool {
        if self.selected_range.is_empty() {
            return false;
        }
        self.delete_range(self.selected_range.clone(), kind);
        true
    }

    fn delete_selection_or_prev_char(&mut self) {
        if self.delete_selection(EditKind::Delete) {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor > 0 {
            let prev = prev_char_boundary(&self.value, cursor);
            self.delete_range(prev..cursor, EditKind::Delete);
        }
    }

    fn delete_selection_or_next_char(&mut self) {
        if self.delete_selection(EditKind::Delete) {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor < self.value.len() {
            let next = next_char_boundary(&self.value, cursor);
            self.delete_range(cursor..next, EditKind::Delete);
        }
    }

    fn delete_prev_word(&mut self) {
        if self.delete_selection(EditKind::Other) {
            return;
        }
        let cursor = self.cursor_offset();
        let target = prev_word_boundary(&self.value, cursor);
        if target < cursor {
            self.delete_range(target..cursor, EditKind::Other);
        }
    }

    fn delete_next_word(&mut self) {
        if self.delete_selection(EditKind::Other) {
            return;
        }
        let cursor = self.cursor_offset();
        let target = next_word_boundary(&self.value, cursor);
        if target > cursor {
            self.delete_range(cursor..target, EditKind::Other);
        }
    }

    fn delete_to_start(&mut self) {
        if self.delete_selection(EditKind::Other) {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor > 0 {
            self.delete_range(0..cursor, EditKind::Other);
        }
    }

    fn delete_to_end(&mut self) {
        if self.delete_selection(EditKind::Other) {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor < self.value.len() {
            self.delete_range(cursor..self.value.len(), EditKind::Other);
        }
    }

    fn move_left(&mut self, extend_selection: bool) {
        let target = if !extend_selection && !self.selected_range.is_empty() {
            self.selected_range.start
        } else {
            prev_char_boundary(&self.value, self.cursor_offset())
        };
        self.move_to(target, extend_selection);
    }

    fn move_right(&mut self, extend_selection: bool) {
        let target = if !extend_selection && !self.selected_range.is_empty() {
            self.selected_range.end
        } else {
            next_char_boundary(&self.value, self.cursor_offset())
        };
        self.move_to(target, extend_selection);
    }

    fn move_word_left(&mut self, extend_selection: bool) {
        let target = if !extend_selection && !self.selected_range.is_empty() {
            self.selected_range.start
        } else {
            prev_word_boundary(&self.value, self.cursor_offset())
        };
        self.move_to(target, extend_selection);
    }

    fn move_word_right(&mut self, extend_selection: bool) {
        let target = if !extend_selection && !self.selected_range.is_empty() {
            self.selected_range.end
        } else {
            next_word_boundary(&self.value, self.cursor_offset())
        };
        self.move_to(target, extend_selection);
    }

    fn copy_selection(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if !self.selected_range.is_empty()
            && let Some(slice) = self.value.get(self.selected_range.clone())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(slice.to_string()));
            return true;
        }
        false
    }

    fn cut_selection(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if !self.copy_selection(cx) {
            return false;
        }
        self.delete_selection(EditKind::Other)
    }

    fn paste_clipboard(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return false;
        };
        let target = self
            .marked_range
            .clone()
            .unwrap_or_else(|| self.selected_range.clone());
        self.record_undo(EditKind::Other);
        self.replace_utf8_range(target, &text);
        true
    }

    /// Replaces `range` with `text` after single-line sanitization. Callers record undo first.
    fn replace_utf8_range(&mut self, range: Range<usize>, text: &str) {
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        let sanitized = sanitize_single_line(text);
        self.value.replace_range(start..end, &sanitized);
        let new_cursor = start + sanitized.len();
        self.selected_range = new_cursor..new_cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.follow_cursor_scroll();
        self.reset_caret_blink();
    }

    #[allow(clippy::too_many_lines)]
    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let extend = mods.shift;

        if self.context_menu_position.is_some() {
            self.context_menu_position = None;
            cx.notify();
            if key == "escape" {
                cx.stop_propagation();
                return;
            }
        }

        // While an IME composition is active, let the platform input method own the keys
        // and block Enter/Tab/Escape from propagating to parent shortcuts/dialogs.
        if self.marked_range.is_some() {
            if key == "escape" {
                if let Some(range) = self.marked_range.take() {
                    let start = clamp_char_boundary(&self.value, range.start);
                    let end = clamp_char_boundary(&self.value, range.end.max(start));
                    if end > start {
                        self.value.replace_range(start..end, "");
                    }
                    self.selected_range = start..start;
                    self.selection_reversed = false;
                    self.last_edit_kind = None;
                }
                self.reset_caret_blink();
                window.notify_text_input_changed(&self.focus_handle);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            } else if matches!(key, "enter" | "tab") {
                cx.stop_propagation();
            }
            return;
        }

        // Command shortcuts (`cmd-a/z/c/x/v` and custom bindings) are handled through
        // GPUI actions; only navigation/deletion combos stay here. Non-matching
        // modifier combinations fall through so they are not swallowed.
        if mods.platform && !mods.control && !mods.alt {
            match key {
                "left" | "up" | "home" => {
                    self.move_to(0, extend);
                    window.notify_text_selection_changed(&self.focus_handle);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "right" | "down" | "end" => {
                    self.move_to(self.value.len(), extend);
                    window.notify_text_selection_changed(&self.focus_handle);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    self.delete_to_start();
                    window.notify_text_input_changed(&self.focus_handle);
                    window.notify_text_selection_changed(&self.focus_handle);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "delete" => {
                    self.delete_to_end();
                    window.notify_text_input_changed(&self.focus_handle);
                    window.notify_text_selection_changed(&self.focus_handle);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        // Emacs-style Control shortcuts that macOS text fields support.
        if mods.control && !mods.platform && !mods.alt {
            let mut content_changed = false;
            let handled = match key {
                "a" | "p" => {
                    self.move_to(0, extend);
                    true
                }
                "e" | "n" => {
                    self.move_to(self.value.len(), extend);
                    true
                }
                "b" => {
                    self.move_left(extend);
                    true
                }
                "f" => {
                    self.move_right(extend);
                    true
                }
                "d" => {
                    self.delete_selection_or_next_char();
                    content_changed = true;
                    true
                }
                "h" => {
                    self.delete_selection_or_prev_char();
                    content_changed = true;
                    true
                }
                "k" => {
                    self.delete_to_end();
                    content_changed = true;
                    true
                }
                _ => false,
            };
            if handled {
                if content_changed {
                    window.notify_text_input_changed(&self.focus_handle);
                }
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        if self.emit_up_down
            && !mods.platform
            && !mods.alt
            && !mods.control
            && matches!(key, "up" | "down")
        {
            cx.emit(if key == "up" {
                TextInputEvent::MoveUp
            } else {
                TextInputEvent::MoveDown
            });
            cx.stop_propagation();
            return;
        }

        let word_modifier = mods.alt || mods.control;
        match key {
            "enter" => {
                cx.emit(TextInputEvent::Submit);
                if self.blur_on_submit {
                    if let Some(handle) = &self.return_focus {
                        window.focus(handle, cx);
                    } else {
                        window.blur(cx);
                    }
                }
                cx.stop_propagation();
            }
            "tab" => {
                if mods.shift {
                    cx.emit(TextInputEvent::PrevField);
                } else {
                    cx.emit(TextInputEvent::NextField);
                }
                cx.stop_propagation();
            }
            "escape" => {
                cx.emit(TextInputEvent::Cancel);
                if let Some(handle) = &self.return_focus {
                    window.focus(handle, cx);
                }
                cx.stop_propagation();
            }
            "backspace" => {
                if word_modifier {
                    self.delete_prev_word();
                } else {
                    self.delete_selection_or_prev_char();
                }
                window.notify_text_input_changed(&self.focus_handle);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                if word_modifier {
                    self.delete_next_word();
                } else {
                    self.delete_selection_or_next_char();
                }
                window.notify_text_input_changed(&self.focus_handle);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                if word_modifier {
                    self.move_word_left(extend);
                } else {
                    self.move_left(extend);
                }
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                if word_modifier {
                    self.move_word_right(extend);
                } else {
                    self.move_right(extend);
                }
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "up" | "home" => {
                self.move_to(0, extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "down" | "end" => {
                self.move_to(self.value.len(), extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<String> {
        let range = utf16_range_to_utf8(&self.value, range_utf16);
        adjusted_range.replace(utf8_range_to_utf16(&self.value, range.clone()));
        self.value.get(range).map(ToString::to_string)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: utf8_range_to_utf16(&self.value, self.selected_range.clone()),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = utf16_range_to_utf8(&self.value, range_utf16);
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        self.selected_range = start..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.follow_cursor_scroll();
        self.last_edit_kind = None;
        self.reset_caret_blink();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<usize> {
        Some(self.value.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| utf8_range_to_utf16(&self.value, range.clone()))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.marked_range = None;
        self.last_edit_kind = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&self.value, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let had_marked = self.marked_range.is_some();
        if had_marked {
            self.last_edit_kind = None;
        } else {
            let kind = if text.chars().count() <= 1 {
                EditKind::Typing
            } else {
                EditKind::Other
            };
            self.record_undo(kind);
        }
        self.replace_utf8_range(range, text);
        window.notify_text_input_changed(&self.focus_handle);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let sanitized = sanitize_single_line(new_text);
        let new_text = sanitized.as_str();
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&self.value, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        if self.marked_range.is_none() && !(new_text.is_empty() && start == end) {
            self.record_undo(EditKind::Other);
        }
        self.value.replace_range(start..end, new_text);

        if new_text.is_empty() {
            self.marked_range = None;
            self.selected_range = start..start;
            self.last_edit_kind = None;
        } else {
            self.marked_range = Some(start..(start + new_text.len()));
            self.selected_range = new_selected_range_utf16.map_or_else(
                || (start + new_text.len())..(start + new_text.len()),
                |rel| {
                    let rel_utf8 = utf16_range_to_utf8(new_text, rel);
                    (start + rel_utf8.start)..(start + rel_utf8.end)
                },
            );
        }
        self.selection_reversed = false;
        self.follow_cursor_scroll();
        self.reset_caret_blink();
        window.notify_text_input_changed(&self.focus_handle);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        let Some(geometry) = self.text_geometry.get() else {
            return Some(element_bounds);
        };
        let bounds = geometry.bounds;
        if self.value.is_empty() {
            return Some(Bounds::from_corners(
                point(bounds.left(), bounds.top()),
                point(bounds.left() + px(1.0), bounds.bottom()),
            ));
        }
        self.ensure_layout(window);
        let line = self.text_layout.as_ref()?;
        let range = utf16_range_to_utf8(&self.value, range_utf16);
        let origin_left = f32::from(bounds.left() - px(geometry.scroll_x));
        let left = f32::from(bounds.left());
        let right = f32::from(bounds.right());
        let start_x = (origin_left + f32::from(line.x_for_index(range.start))).clamp(left, right);
        let end_x = (origin_left + f32::from(line.x_for_index(range.end)))
            .clamp(start_x, right)
            .max(start_x);
        Some(Bounds::from_corners(
            point(px(start_x), bounds.top()),
            point(px(end_x), bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, element_bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<usize> {
        if self.value.is_empty() {
            return Some(0);
        }
        self.ensure_layout(window);
        let utf8 = self.byte_index_for_point(point)?;
        Some(utf8_offset_to_utf16(&self.value, utf8))
    }
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    fn context_menu_item(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        theme: Theme,
        cx: &mut Context<'_, Self>,
        action: fn(&mut Self, &mut Window, &mut Context<'_, Self>),
    ) -> impl IntoElement {
        let entry = div()
            .id(id)
            .h(px(28.0))
            .px_2p5()
            .rounded(px(5.0))
            .flex()
            .items_center()
            .text_size(theme.font_px(13.0))
            .text_color(if enabled {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child(label);
        if enabled {
            entry
                .cursor_pointer()
                .hover(move |s| s.bg(theme.surface_hover))
                .active(move |s| s.bg(theme.surface_active))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.context_menu_position = None;
                        action(this, window, cx);
                        cx.notify();
                    }),
                )
        } else {
            entry
        }
    }

    fn render_context_menu(
        position: Point<Pixels>,
        has_selection: bool,
        theme: Theme,
        cx: &mut Context<'_, Self>,
    ) -> impl IntoElement {
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .w(px(150.0))
                        .p_1()
                        .rounded(px(8.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_this, _event, _window, cx| {
                                cx.stop_propagation();
                            }),
                        )
                        .child(Self::context_menu_item(
                            "text-input-menu-cut",
                            "剪切",
                            has_selection,
                            theme,
                            cx,
                            |this, window, cx| {
                                if this.cut_selection(cx) {
                                    window.notify_text_input_changed(&this.focus_handle);
                                    window.notify_text_selection_changed(&this.focus_handle);
                                }
                            },
                        ))
                        .child(Self::context_menu_item(
                            "text-input-menu-copy",
                            "复制",
                            has_selection,
                            theme,
                            cx,
                            |this, _window, cx| {
                                let _ = this.copy_selection(cx);
                            },
                        ))
                        .child(Self::context_menu_item(
                            "text-input-menu-paste",
                            "粘贴",
                            true,
                            theme,
                            cx,
                            |this, window, cx| {
                                if this.paste_clipboard(cx) {
                                    window.notify_text_input_changed(&this.focus_handle);
                                    window.notify_text_selection_changed(&this.focus_handle);
                                }
                            },
                        ))
                        .child(Self::context_menu_item(
                            "text-input-menu-select-all",
                            "全选",
                            true,
                            theme,
                            cx,
                            |this, window, _cx| {
                                this.select_all();
                                window.notify_text_selection_changed(&this.focus_handle);
                            },
                        )),
                ),
        )
        .with_priority(3)
    }
}

impl Render for TextInput {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let is_focused = self.focus_handle.is_focused(window);
        if self.was_focused && !is_focused {
            self.marked_range = None;
            let entity = cx.entity();
            let blur_session = self.session_id;
            window.defer(cx, move |_window, cx| {
                entity.update(cx, |this, cx| {
                    if !this.was_focused && this.session_id == blur_session {
                        cx.emit(TextInputEvent::Blur);
                    }
                });
            });
        }
        self.was_focused = is_focused;
        let is_window_active = window.is_window_active();
        let is_active = is_focused && is_window_active;
        let is_empty = self.value.is_empty();
        let is_dragging = self.selection_drag == SelectionDrag::Active;
        let focus_handle = self.focus_handle.clone();
        let entity = cx.entity();
        self.font_size = theme.font_px(self.custom_font_size.unwrap_or(13.0));

        if is_active {
            if self.caret_blink_task.is_none() {
                self.caret_phase = CaretPhase::Visible;
                self.caret_blink_task = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(530))
                            .await;
                        if this
                            .update(cx, |this, cx| {
                                this.caret_phase = match this.caret_phase {
                                    CaretPhase::Visible => CaretPhase::Hidden,
                                    CaretPhase::Hidden => CaretPhase::Visible,
                                };
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
        } else {
            self.caret_blink_task = None;
            self.caret_phase = CaretPhase::Visible;
        }

        let border_color = if self.embedded {
            gpui::transparent_black()
        } else if self.error_highlight {
            theme.danger
        } else if is_active {
            theme.accent
        } else if self.borderless {
            gpui::transparent_black()
        } else {
            theme.border
        };
        let bg_color = if self.embedded || (self.borderless && !is_active && !self.error_highlight)
        {
            gpui::transparent_black()
        } else {
            theme.surface
        };
        let borderless_idle = self.borderless && !self.embedded && !is_active;

        let sel_start = clamp_char_boundary(&self.value, self.selected_range.start);
        let sel_end = clamp_char_boundary(&self.value, self.selected_range.end.max(sel_start));
        let has_selection = sel_start < sel_end;
        let cursor_idx = clamp_char_boundary(&self.value, self.cursor_offset());

        if is_empty {
            self.text_layout = None;
            self.layout_cache = None;
        } else {
            let layout_matches = self.layout_cache.as_ref().is_some_and(|cache| {
                cache.value == self.value
                    && cache.marked_range == self.marked_range
                    && cache.color == theme.text_primary
                    && cache.font_size == self.font_size
            });
            if !layout_matches {
                self.text_layout = self.shape_value(window, theme.text_primary);
                self.layout_cache = Some(LayoutCache {
                    value: self.value.clone(),
                    marked_range: self.marked_range.clone(),
                    color: theme.text_primary,
                    font_size: self.font_size,
                });
            }
        }
        let placeholder_line = if is_empty && !self.placeholder.is_empty() {
            let placeholder_matches = self.placeholder_cache.as_ref().is_some_and(
                |(cached_text, cached_color, cached_size)| {
                    cached_text == &self.placeholder
                        && *cached_color == theme.text_muted
                        && *cached_size == self.font_size
                },
            );
            if !placeholder_matches || self.placeholder_layout.is_none() {
                self.placeholder_layout = Some(self.shape_placeholder(window, theme.text_muted));
                self.placeholder_cache =
                    Some((self.placeholder.clone(), theme.text_muted, self.font_size));
            }
            self.placeholder_layout.clone()
        } else {
            None
        };

        let measured_viewport = self.last_viewport_width.get();
        if is_empty || !is_focused {
            self.scroll_x = 0.0;
            self.scroll_mode = ScrollMode::FollowCursor;
        } else if let Some(shaped) = &self.text_layout {
            let inner_w = measured_viewport.max(20.0);
            let total_w = f32::from(shaped.width);
            if self.scroll_mode == ScrollMode::FollowCursor && measured_viewport > 4.0 {
                let cursor_x = f32::from(shaped.x_for_index(cursor_idx));
                if cursor_x - self.scroll_x > inner_w - 4.0 {
                    self.scroll_x = cursor_x - (inner_w - 4.0);
                } else if cursor_x - self.scroll_x < 0.0 {
                    self.scroll_x = cursor_x;
                }
            }
            let max_scroll = (total_w - inner_w + 6.0).max(0.0);
            self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
        }

        let scroll_offset = self.scroll_x;
        let viewport_cell = Rc::clone(&self.last_viewport_width);
        let geometry_cell = Rc::clone(&self.text_geometry);
        let shaped_for_paint = self.text_layout.clone();
        let show_selection = is_active && has_selection;
        let show_caret = is_active && self.caret_phase == CaretPhase::Visible;
        let menu_position = self.context_menu_position;

        let input = div()
            .relative()
            .track_focus(&self.focus_handle)
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_down_out(cx.listener(Self::on_mouse_down_out))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &UndoAction, window, cx| {
                if this.marked_range.is_some() {
                    return;
                }
                if this.undo() {
                    window.notify_text_input_changed(&this.focus_handle);
                    window.notify_text_selection_changed(&this.focus_handle);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &RedoAction, window, cx| {
                if this.marked_range.is_some() {
                    return;
                }
                if this.redo() {
                    window.notify_text_input_changed(&this.focus_handle);
                    window.notify_text_selection_changed(&this.focus_handle);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CopyAction, _window, cx| {
                if this.marked_range.is_some() {
                    return;
                }
                let _ = this.copy_selection(cx);
            }))
            .on_action(cx.listener(|this, _: &CutAction, window, cx| {
                if this.marked_range.is_some() {
                    return;
                }
                if this.cut_selection(cx) {
                    window.notify_text_input_changed(&this.focus_handle);
                    window.notify_text_selection_changed(&this.focus_handle);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &PasteAction, window, cx| {
                if let Some(range) = this.marked_range.take() {
                    let start = clamp_char_boundary(&this.value, range.start);
                    let end = clamp_char_boundary(&this.value, range.end.max(start));
                    this.value.replace_range(start..end, "");
                    this.selected_range = start..start;
                    this.selection_reversed = false;
                }
                if this.paste_clipboard(cx) {
                    window.notify_text_input_changed(&this.focus_handle);
                    window.notify_text_selection_changed(&this.focus_handle);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAllAction, window, cx| {
                if this.marked_range.is_some() {
                    return;
                }
                this.select_all();
                window.notify_text_selection_changed(&this.focus_handle);
                cx.notify();
            }))
            .w_full()
            .h(if self.in_cell { px(32.0) } else { px(28.0) })
            .px(if self.embedded { px(0.0) } else { px(8.0) })
            .flex()
            .items_center()
            .rounded(if self.in_cell {
                px(4.0)
            } else if self.borderless {
                px(6.0)
            } else {
                px(7.0)
            })
            .bg(bg_color)
            .when(borderless_idle, |el| {
                el.hover(move |s| s.bg(theme.surface_hover))
            })
            .when(!self.embedded, |el| {
                el.border_1().border_color(border_color)
            })
            .when(is_active && !self.embedded, |el| {
                let ring_color = if self.error_highlight {
                    theme.danger.opacity(0.25)
                } else {
                    theme.accent.opacity(0.25)
                };
                el.shadow(vec![BoxShadow {
                    color: ring_color,
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(2.0),
                    inset: false,
                }])
            })
            .text_size(self.font_size)
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, cx| {
                                geometry_cell.set(Some(TextGeometry {
                                    bounds,
                                    scroll_x: scroll_offset,
                                }));
                                viewport_cell.set(f32::from(bounds.size.width));
                                window.handle_input(
                                    &focus_handle,
                                    ElementInputHandler::new(bounds, entity.clone()),
                                    cx,
                                );
                                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                    let line_origin =
                                        point(bounds.left() - px(scroll_offset), bounds.top());
                                    let line_height = bounds.size.height;
                                    if let Some(line) = &shaped_for_paint {
                                        if show_selection
                                            && let Some(x_range) =
                                                selection_x_range(line, sel_start, sel_end)
                                        {
                                            let selection_height =
                                                17.0_f32.min(f32::from(line_height));
                                            let selection_top =
                                                (f32::from(line_height) - selection_height) / 2.0;
                                            let selection_bottom = selection_top + selection_height;
                                            let selection_bounds = Bounds::from_corners(
                                                point(
                                                    line_origin.x + x_range.0,
                                                    bounds.top() + px(selection_top),
                                                ),
                                                point(
                                                    line_origin.x + x_range.1,
                                                    bounds.top() + px(selection_bottom),
                                                ),
                                            );
                                            window.paint_quad(fill(
                                                selection_bounds,
                                                theme.accent.opacity(0.28),
                                            ));
                                        }
                                        let _ = line.paint(
                                            line_origin,
                                            line_height,
                                            gpui::TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                        if show_caret && !has_selection {
                                            let caret_x =
                                                line_origin.x + line.x_for_index(cursor_idx);
                                            let top = f32::from(bounds.top())
                                                + (f32::from(line_height) - 15.0).max(0.0) / 2.0;
                                            let caret_bounds = Bounds::from_corners(
                                                point(px(f32::from(caret_x)), px(top)),
                                                point(px(f32::from(caret_x) + 1.5), px(top + 15.0)),
                                            );
                                            window.paint_quad(fill(caret_bounds, theme.accent));
                                        }
                                    } else {
                                        if let Some(placeholder) = &placeholder_line {
                                            let placeholder_origin =
                                                point(bounds.left() + px(2.0), bounds.top());
                                            let _ = placeholder.paint(
                                                placeholder_origin,
                                                line_height,
                                                gpui::TextAlign::Left,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                        if show_caret {
                                            let top = f32::from(bounds.top())
                                                + (f32::from(line_height) - 15.0).max(0.0) / 2.0;
                                            let caret_bounds = Bounds::from_corners(
                                                point(bounds.left(), px(top)),
                                                point(bounds.left() + px(1.5), px(top + 15.0)),
                                            );
                                            window.paint_quad(fill(caret_bounds, theme.accent));
                                        }
                                    }
                                });
                                if is_dragging {
                                    let weak_entity = entity.downgrade();
                                    window.on_mouse_event(
                                        move |event: &MouseMoveEvent, phase, event_window, cx| {
                                            if phase != DispatchPhase::Bubble {
                                                return;
                                            }
                                            let _ = weak_entity.update(cx, |this, cx| {
                                                this.on_global_mouse_move(event, event_window, cx);
                                            });
                                        },
                                    );
                                    let weak_entity = entity.downgrade();
                                    window.on_mouse_event(
                                        move |event: &MouseUpEvent, phase, _event_window, cx| {
                                            if phase != DispatchPhase::Capture
                                                || event.button != MouseButton::Left
                                            {
                                                return;
                                            }
                                            let _ = weak_entity.update(cx, |this, _cx| {
                                                this.finish_mouse_selection();
                                            });
                                        },
                                    );
                                }
                            },
                        )
                        .size_full(),
                    ),
            );

        if let Some(position) = menu_position {
            input.child(Self::render_context_menu(
                position,
                has_selection,
                theme,
                cx,
            ))
        } else {
            input
        }
    }
}

fn selection_x_range(line: &ShapedLine, start: usize, end: usize) -> Option<(Pixels, Pixels)> {
    if start >= end {
        return None;
    }
    Some((line.x_for_index(start), line.x_for_index(end)))
}

fn sanitize_single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if ch == '\n' || ch == '\t' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out
}

fn clamp_char_boundary(s: &str, offset: usize) -> usize {
    let mut idx = offset.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn prev_char_boundary(s: &str, offset: usize) -> usize {
    let clamped = clamp_char_boundary(s, offset);
    s[..clamped]
        .char_indices()
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

fn next_char_boundary(s: &str, offset: usize) -> usize {
    let clamped = clamp_char_boundary(s, offset);
    s[clamped..]
        .chars()
        .next()
        .map_or(s.len(), |ch| clamped + ch.len_utf8())
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_word_click_char(ch: char) -> bool {
    is_word_char(ch) || matches!(ch, '-' | '\'' | '\u{2019}' | '.' | '@' | '+')
}

fn prev_word_boundary(s: &str, offset: usize) -> usize {
    let mut idx = clamp_char_boundary(s, offset);
    while idx > 0 {
        let Some((prev, ch)) = s[..idx].char_indices().next_back() else {
            break;
        };
        if is_word_char(ch) {
            break;
        }
        idx = prev;
    }
    while idx > 0 {
        let Some((prev, ch)) = s[..idx].char_indices().next_back() else {
            break;
        };
        if !is_word_char(ch) {
            break;
        }
        idx = prev;
    }
    idx
}

fn next_word_boundary(s: &str, offset: usize) -> usize {
    let mut idx = clamp_char_boundary(s, offset);
    while let Some(ch) = s[idx..].chars().next() {
        if is_word_char(ch) {
            break;
        }
        idx += ch.len_utf8();
    }
    while let Some(ch) = s[idx..].chars().next() {
        if !is_word_char(ch) {
            break;
        }
        idx += ch.len_utf8();
    }
    idx
}

fn utf8_offset_to_utf16(s: &str, offset: usize) -> usize {
    let clamped = clamp_char_boundary(s, offset);
    s[..clamped].encode_utf16().count()
}

fn utf16_offset_to_utf8(s: &str, utf16_offset: usize) -> usize {
    let mut utf16_count = 0;
    for (byte_idx, ch) in s.char_indices() {
        if utf16_count >= utf16_offset {
            return byte_idx;
        }
        utf16_count += ch.len_utf16();
    }
    s.len()
}

fn utf8_range_to_utf16(s: &str, range: Range<usize>) -> Range<usize> {
    utf8_offset_to_utf16(s, range.start)..utf8_offset_to_utf16(s, range.end)
}

fn utf16_range_to_utf8(s: &str, range: Range<usize>) -> Range<usize> {
    utf16_offset_to_utf8(s, range.start)..utf16_offset_to_utf8(s, range.end)
}

#[cfg(test)]
mod tests {
    use super::{
        TextInput, next_word_boundary, prev_word_boundary, utf8_range_to_utf16, utf16_range_to_utf8,
    };
    use crate::Theme;
    use gpui::{
        Context, Entity, EntityInputHandler, Focusable, IntoElement, Modifiers, MouseButton,
        MouseDownEvent, MouseUpEvent, Pixels, Point, Render, TestAppContext, VisualTestContext,
        Window, div, point, prelude::*, px,
    };

    struct InputHarness {
        input: Entity<TextInput>,
    }

    impl Render for InputHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut Context<'_, Self>,
        ) -> impl IntoElement {
            div().size_full().child(self.input.clone())
        }
    }

    fn with_input(value: &str, test: impl FnOnce(&mut VisualTestContext, Entity<TextInput>)) {
        let mut cx = TestAppContext::single();
        cx.update(|cx| {
            cx.set_global(Theme::light());
            crate::actions::register_keybindings(cx, &std::collections::BTreeMap::new());
        });
        let initial = value.to_string();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| {
                let mut input = TextInput::new("", cx);
                input.set_value(initial, cx);
                input
            });
            let focus_handle = input.read(cx).focus_handle(cx);
            window.focus(&focus_handle, cx);
            InputHarness { input }
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        let input = cx.read(|cx| view.read(cx).input.clone());
        test(cx, input);
    }

    fn state(
        cx: &VisualTestContext,
        input: &Entity<TextInput>,
    ) -> (String, std::ops::Range<usize>) {
        cx.read(|cx| {
            let input = input.read(cx);
            (input.value.clone(), input.selected_range.clone())
        })
    }

    /// Returns a window-space point over the character boundary at byte `index`.
    fn point_for_index(
        cx: &VisualTestContext,
        input: &Entity<TextInput>,
        index: usize,
    ) -> Point<Pixels> {
        cx.read(|cx| {
            let input = input.read(cx);
            match (input.text_geometry.get(), input.text_layout.as_ref()) {
                (Some(geometry), Some(layout)) => point(
                    geometry.bounds.left() - px(geometry.scroll_x) + layout.x_for_index(index),
                    geometry.bounds.top() + px(4.0),
                ),
                _ => point(px(0.0), px(0.0)),
            }
        })
    }

    #[test]
    fn word_boundaries_handle_ascii_and_cjk() {
        assert_eq!(prev_word_boundary("hello world", 11), 6);
        assert_eq!(prev_word_boundary("hello world", 6), 0);
        assert_eq!(prev_word_boundary("hello, world!", 12), 7);
        assert_eq!(next_word_boundary("hello world", 0), 5);
        assert_eq!(next_word_boundary("hello world", 5), 11);
        assert_eq!(next_word_boundary("hello, world!", 0), 5);

        let cjk = "张三, 李四";
        assert_eq!(prev_word_boundary(cjk, cjk.len()), cjk.len() - 6);
        assert_eq!(next_word_boundary(cjk, 0), 6);
    }

    #[test]
    fn utf8_utf16_conversion_handles_cjk_and_uppercase() {
        let sample = "Flux项目ABC";
        let utf16 = utf8_range_to_utf16(sample, 0..sample.len());
        assert_eq!(utf16, 0..9);
        let back = utf16_range_to_utf8(sample, 4..6);
        assert_eq!(&sample[back], "项目");
    }

    #[test]
    fn keyboard_shortcuts_support_macos_movement_and_selection() {
        with_input("hello world", |cx, input| {
            // Alt/Ctrl+Arrow move by word; Shift extends selection; Cmd jumps to edges.
            cx.simulate_keystrokes("alt-left");
            assert_eq!(state(cx, &input).1, 6..6);

            cx.simulate_keystrokes("ctrl-left");
            assert_eq!(state(cx, &input).1, 0..0);

            cx.simulate_keystrokes("ctrl-right");
            assert_eq!(state(cx, &input).1, 5..5);

            cx.simulate_keystrokes("ctrl-right shift-left");
            assert_eq!(state(cx, &input).1, 10..11);
            cx.simulate_keystrokes("shift-left");
            assert_eq!(state(cx, &input).1, 9..11);

            cx.simulate_keystrokes("cmd-left");
            assert_eq!(state(cx, &input).1, 0..0);
            cx.simulate_keystrokes("cmd-shift-right");
            assert_eq!(state(cx, &input).1, 0..11);
            cx.simulate_keystrokes("shift-left");
            assert_eq!(state(cx, &input).1, 0..10);

            cx.simulate_keystrokes("cmd-left shift-right");
            assert_eq!(state(cx, &input).1, 0..1);

            cx.simulate_keystrokes("ctrl-a ctrl-d");
            let (value, range) = state(cx, &input);
            assert_eq!(value, "ello world");
            assert_eq!(range, 0..0);

            cx.simulate_keystrokes("ctrl-e");
            assert_eq!(state(cx, &input).1, 10..10);
            cx.simulate_keystrokes("ctrl-a ctrl-k");
            let (value, range) = state(cx, &input);
            assert_eq!(value, "");
            assert_eq!(range, 0..0);
        });
    }

    #[test]
    fn keyboard_shortcuts_delete_words_and_to_line_edges() {
        with_input("hello world", |cx, input| {
            cx.simulate_keystrokes("alt-backspace");
            let (value, range) = state(cx, &input);
            assert_eq!(value, "hello ");
            assert_eq!(range, 6..6);

            cx.simulate_keystrokes("ctrl-backspace");
            let (value, range) = state(cx, &input);
            assert_eq!(value, "");
            assert_eq!(range, 0..0);

            cx.update(|_, cx| input.update(cx, |input, cx| input.set_value("hello world", cx)));
            cx.simulate_keystrokes("cmd-backspace");
            assert_eq!(state(cx, &input).0, "");

            cx.update(|_, cx| input.update(cx, |input, cx| input.set_value("hello world", cx)));
            cx.simulate_keystrokes("cmd-left cmd-delete");
            assert_eq!(state(cx, &input).0, "");

            cx.update(|_, cx| input.update(cx, |input, cx| input.set_value("hello world", cx)));
            cx.simulate_keystrokes("cmd-left alt-delete");
            assert_eq!(state(cx, &input).0, " world");
        });
    }

    #[test]
    fn mouse_click_moves_caret_shift_click_extends_and_drag_selects() {
        with_input("hello world", |cx, input| {
            let middle = point_for_index(cx, &input, 5);
            cx.simulate_click(middle, Modifiers::none());
            assert_eq!(state(cx, &input).1, 5..5);

            let start = point_for_index(cx, &input, 2);
            cx.simulate_click(start, Modifiers::none());
            assert_eq!(state(cx, &input).1, 2..2);

            let end = point_for_index(cx, &input, 8);
            cx.simulate_click(
                end,
                Modifiers {
                    shift: true,
                    ..Modifiers::none()
                },
            );
            assert_eq!(state(cx, &input).1, 2..8);

            cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
            cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
            assert_eq!(state(cx, &input).1, 2..8);

            // Dragging past the end of the text clamps the caret to the end.
            cx.simulate_mouse_down(end, MouseButton::Left, Modifiers::none());
            let past_end = point(px(10_000.0), end.y);
            cx.simulate_mouse_move(past_end, Some(MouseButton::Left), Modifiers::none());
            cx.simulate_mouse_up(past_end, MouseButton::Left, Modifiers::none());
            assert_eq!(state(cx, &input).1, 8..11);
        });
    }

    #[test]
    fn double_click_selects_word_and_cjk_clicks_snap_to_char_boundaries() {
        with_input("hello world", |cx, input| {
            let point = point_for_index(cx, &input, 7);
            cx.simulate_event(MouseDownEvent {
                position: point,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 2,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                position: point,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 2,
            });
            assert_eq!(state(cx, &input).1, 6..11);
        });

        with_input("user@example.com", |cx, input| {
            let point = point_for_index(cx, &input, 2);
            cx.simulate_event(MouseDownEvent {
                position: point,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 2,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                position: point,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 2,
            });
            let (value, range) = state(cx, &input);
            assert_eq!(range, 0..value.len());
        });

        with_input("你好世界", |cx, input| {
            let point = point_for_index(cx, &input, 3);
            cx.simulate_click(point, Modifiers::none());
            assert_eq!(state(cx, &input).1, 3..3);
        });
    }

    #[test]
    fn undo_redo_and_single_line_sanitization() {
        with_input("", |cx, input| {
            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, "a", window, cx);
                    input.replace_text_in_range(None, "b", window, cx);
                });
            });
            assert_eq!(state(cx, &input).0, "ab");

            cx.simulate_keystrokes("cmd-z");
            assert_eq!(state(cx, &input).0, "");

            cx.simulate_keystrokes("cmd-shift-z");
            assert_eq!(state(cx, &input).0, "ab");

            cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, "x\r\ny\tz", window, cx);
                });
            });
            assert_eq!(state(cx, &input).0, "abx y z");
        });
    }

    #[test]
    fn right_click_opens_context_menu_and_outside_click_closes_it() {
        with_input("hello", |cx, input| {
            let click_pos = point_for_index(cx, &input, 1);
            cx.simulate_event(MouseDownEvent {
                position: click_pos,
                button: MouseButton::Right,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            });
            assert!(cx.read(|cx| input.read(cx).context_menu_position.is_some()));
            cx.simulate_click(point(px(10_000.0), px(10_000.0)), Modifiers::none());
            assert!(cx.read(|cx| input.read(cx).context_menu_position.is_none()));
        });
    }
}
