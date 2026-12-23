use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, DispatchPhase, Div, ElementInputHandler,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollEvent,
    ShapedLine, SharedString, Task, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div,
    fill, point, prelude::*, px,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::Theme;
use crate::actions::{CopyAction, CutAction, PasteAction, RedoAction, SelectAllAction, UndoAction};

const PADDING_X: f32 = 8.0;
const PADDING_Y: f32 = 6.0;

/// Events emitted by the multiline Markdown editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultilineInputEvent {
    Changed,
    Submit,
    Cancel,
}

#[derive(Clone)]
struct EditSnapshot {
    value: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
}

#[derive(Clone)]
struct VisualLine {
    start: usize,
    end: usize,
    shaped: ShapedLine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionDrag {
    Idle,
    Active,
}

#[derive(PartialEq)]
struct LayoutKey {
    value: String,
    wrap_width_bits: u32,
    font_size_bits: u32,
    color: Hsla,
    placeholder_color: Hsla,
    marked_range: Option<Range<usize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Delete,
    Other,
}

/// Multi-line plain-text input with soft wrapping, vertical scrolling, selection,
/// IME composition, local undo/redo, and `Cmd+Enter` submit support.
pub struct MultilineInput {
    focus_handle: FocusHandle,
    return_focus: Option<FocusHandle>,
    value: String,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    undo_stack: Vec<EditSnapshot>,
    redo_stack: Vec<EditSnapshot>,
    last_edit_kind: Option<EditKind>,
    preferred_x: Option<f32>,
    scroll_y: f32,
    needs_follow_cursor: bool,
    viewport_width: Rc<Cell<f32>>,
    viewport_height: Rc<Cell<f32>>,
    lines: Rc<[VisualLine]>,
    placeholder_line: Option<Rc<ShapedLine>>,
    layout_key: Option<LayoutKey>,
    geometry: Rc<Cell<Bounds<Pixels>>>,
    caret_blink: bool,
    caret_blink_task: Option<Task<()>>,
    selection_drag: SelectionDrag,
    font_size: Pixels,
}

impl MultilineInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<'_, Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            return_focus: None,
            value: String::new(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_edit_kind: None,
            preferred_x: None,
            scroll_y: 0.0,
            needs_follow_cursor: false,
            viewport_width: Rc::new(Cell::new(0.0)),
            viewport_height: Rc::new(Cell::new(0.0)),
            lines: Rc::from([]),
            placeholder_line: None,
            layout_key: None,
            geometry: Rc::new(Cell::new(Bounds::default())),
            caret_blink: true,
            caret_blink_task: None,
            selection_drag: SelectionDrag::Idle,
            font_size: px(13.0),
        }
    }

    /// Configures a focus handle to receive focus when the user clicks outside
    /// this input or presses Escape.
    pub fn with_return_focus(mut self, handle: FocusHandle) -> Self {
        self.return_focus = Some(handle);
        self
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<'_, Self>) {
        self.value = value.into();
        let len = self.value.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.scroll_y = 0.0;
        self.layout_key = None;
        cx.notify();
    }

    pub fn select_all_text(&mut self, cx: &mut Context<'_, Self>) {
        self.selected_range = 0..self.value.len();
        self.selection_reversed = false;
        self.marked_range = None;
        self.preferred_x = None;
        cx.notify();
    }

    fn snapshot(&self) -> EditSnapshot {
        EditSnapshot {
            value: self.value.clone(),
            selected_range: self.selected_range.clone(),
            selection_reversed: self.selection_reversed,
        }
    }

    fn record_undo(&mut self) {
        self.record_undo_kind(EditKind::Other);
    }

    fn record_undo_kind(&mut self, kind: EditKind) {
        let should_coalesce = matches!(kind, EditKind::Typing | EditKind::Delete)
            && self.last_edit_kind == Some(kind)
            && !self.undo_stack.is_empty();
        if !should_coalesce {
            self.undo_stack.push(self.snapshot());
            if self.undo_stack.len() > 200 {
                self.undo_stack.remove(0);
            }
        }
        self.last_edit_kind = Some(kind);
        self.redo_stack.clear();
    }

    fn restore_snapshot(&mut self, snapshot: EditSnapshot) {
        self.value = snapshot.value;
        let len = self.value.len();
        let start = clamp_boundary(&self.value, snapshot.selected_range.start.min(len));
        let end = clamp_boundary(&self.value, snapshot.selected_range.end.max(start).min(len));
        self.selected_range = start..end;
        self.selection_reversed = snapshot.selection_reversed;
        self.marked_range = None;
        self.last_edit_kind = None;
        self.needs_follow_cursor = true;
        self.layout_key = None;
    }

    fn undo(&mut self) -> bool {
        let Some(previous) = self.undo_stack.pop() else {
            return false;
        };
        self.last_edit_kind = None;
        self.redo_stack.push(self.snapshot());
        self.restore_snapshot(previous);
        true
    }

    fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.last_edit_kind = None;
        self.undo_stack.push(self.snapshot());
        self.restore_snapshot(next);
        true
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn replace_utf8_range(&mut self, range: Range<usize>, text: &str) {
        let start = clamp_boundary(&self.value, range.start);
        let end = clamp_boundary(&self.value, range.end.max(start));
        self.value.replace_range(start..end, text);
        let cursor = start + text.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.layout_key = None;
    }

    fn selected_text(&self) -> Option<String> {
        if self.selected_range.is_empty() {
            return None;
        }
        let start = clamp_boundary(&self.value, self.selected_range.start);
        let end = clamp_boundary(&self.value, self.selected_range.end.max(start));
        self.value.get(start..end).map(ToString::to_string)
    }

    fn delete_selection(&mut self) -> bool {
        if self.selected_range.is_empty() {
            return false;
        }
        let start = clamp_boundary(&self.value, self.selected_range.start);
        let end = clamp_boundary(&self.value, self.selected_range.end.max(start));
        self.record_undo();
        self.replace_utf8_range(start..end, "");
        true
    }

    fn move_to(&mut self, index: usize, extend: bool) {
        self.caret_blink = true;
        self.needs_follow_cursor = true;
        let index = clamp_boundary(&self.value, index);
        if extend {
            let anchor = if self.selection_reversed {
                self.selected_range.end
            } else {
                self.selected_range.start
            };
            if index < anchor {
                self.selected_range = index..anchor;
                self.selection_reversed = true;
            } else {
                self.selected_range = anchor..index;
                self.selection_reversed = false;
            }
        } else {
            self.selected_range = index..index;
            self.selection_reversed = false;
        }
    }

    fn move_left(&mut self, extend: bool) {
        let cursor = self.cursor_offset();
        let next = if !extend && !self.selected_range.is_empty() {
            self.selected_range.start
        } else {
            prev_char_boundary(&self.value, cursor)
        };
        self.move_to(next, extend);
    }

    fn move_right(&mut self, extend: bool) {
        let cursor = self.cursor_offset();
        let next = if !extend && !self.selected_range.is_empty() {
            self.selected_range.end
        } else {
            next_char_boundary(&self.value, cursor)
        };
        self.move_to(next, extend);
    }

    fn move_word_left(&mut self, extend: bool) {
        let cursor = self.cursor_offset();
        let target = prev_word_boundary(&self.value, cursor);
        self.preferred_x = None;
        self.move_to(target, extend);
    }

    fn move_word_right(&mut self, extend: bool) {
        let cursor = self.cursor_offset();
        let target = next_word_boundary(&self.value, cursor);
        self.preferred_x = None;
        self.move_to(target, extend);
    }

    fn select_word_at(&mut self, offset: usize) {
        let range = word_range_at(&self.value, offset);
        self.selected_range = range;
        self.selection_reversed = false;
        self.preferred_x = None;
        self.last_edit_kind = None;
    }

    fn move_vertical(&mut self, down: bool, extend: bool) {
        let cursor = self.cursor_offset();
        if !self.lines.is_empty() {
            let line_index = self
                .lines
                .iter()
                .position(|line| cursor >= line.start && cursor <= line.end)
                .unwrap_or_else(|| self.lines.len().saturating_sub(1));
            let current_line = &self.lines[line_index];
            let local_offset = cursor
                .saturating_sub(current_line.start)
                .min(current_line.end.saturating_sub(current_line.start));
            let target_x = self
                .preferred_x
                .unwrap_or_else(|| f32::from(current_line.shaped.x_for_index(local_offset)));
            self.preferred_x = Some(target_x);
            let target_line_index = if down {
                if line_index + 1 >= self.lines.len() {
                    self.move_to(self.value.len(), extend);
                    return;
                }
                line_index + 1
            } else {
                if line_index == 0 {
                    self.move_to(0, extend);
                    return;
                }
                line_index - 1
            };
            let target_line = &self.lines[target_line_index];
            let relative = target_line.shaped.closest_index_for_x(px(target_x));
            let target_offset = (target_line.start + relative).min(target_line.end);
            self.move_to(target_offset, extend);
            return;
        }
        let line_start = self.value[..cursor]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = self.value[cursor..]
            .find('\n')
            .map_or(self.value.len(), |offset| cursor + offset);
        let column = self.value[line_start..cursor].chars().count();
        let target_start = if down {
            if line_end == self.value.len() {
                self.value.len()
            } else {
                line_end + 1
            }
        } else if line_start == 0 {
            0
        } else {
            self.value[..line_start - 1]
                .rfind('\n')
                .map_or(0, |index| index + 1)
        };
        let target_end = self.value[target_start..]
            .find('\n')
            .map_or(self.value.len(), |offset| target_start + offset);
        let mut index = target_start;
        for (count, (offset, ch)) in self.value[target_start..target_end]
            .char_indices()
            .enumerate()
        {
            if count == column {
                index = target_start + offset;
                break;
            }
            index = target_start + offset + ch.len_utf8();
        }
        if column == 0 {
            index = target_start;
        }
        self.move_to(index, extend);
    }

    fn line_start(&self, index: usize) -> usize {
        let index = clamp_boundary(&self.value, index);
        self.value[..index].rfind('\n').map_or(0, |pos| pos + 1)
    }

    fn line_end(&self, index: usize) -> usize {
        let index = clamp_boundary(&self.value, index);
        self.value[index..]
            .find('\n')
            .map_or(self.value.len(), |offset| index + offset)
    }

    fn delete_backward(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor == 0 {
            return;
        }
        let start = if word {
            let line_start = self.line_start(cursor);
            if cursor == line_start && line_start > 0 {
                line_start - 1
            } else {
                // First skip any trailing whitespace before the cursor so Option+Backspace
                // never stalls on whitespace (r4-P2-2).
                let mut scan_end = cursor;
                for (offset, ch) in self.value[line_start..cursor].char_indices().rev() {
                    if ch.is_whitespace() {
                        scan_end = line_start + offset;
                    } else {
                        break;
                    }
                }
                let mut index = line_start;
                for (offset, ch) in self.value[line_start..scan_end].char_indices().rev() {
                    if ch.is_whitespace() {
                        index = line_start + offset + ch.len_utf8();
                        break;
                    }
                }
                index
            }
        } else {
            prev_char_boundary(&self.value, cursor)
        };
        if start >= cursor {
            return;
        }
        self.record_undo_kind(EditKind::Delete);
        self.replace_utf8_range(start..cursor, "");
    }

    fn delete_forward(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor >= self.value.len() {
            return;
        }
        let end = next_char_boundary(&self.value, cursor);
        self.record_undo_kind(EditKind::Delete);
        self.replace_utf8_range(cursor..end, "");
    }

    fn copy_selection(&self, cx: &mut App) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    fn cut_selection(&mut self, cx: &mut App) -> bool {
        if !self.copy_selection(cx) {
            return false;
        }
        self.delete_selection()
    }

    fn paste_clipboard(&mut self, cx: &mut App) -> bool {
        if self.marked_range.is_some() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let Some(text) = item.text() else {
            return false;
        };
        self.record_undo();
        let range = self
            .marked_range
            .take()
            .unwrap_or_else(|| self.selected_range.clone());
        self.replace_utf8_range(range, &text);
        true
    }

    fn record_change(&mut self, cx: &mut Context<'_, Self>) {
        self.caret_blink = true;
        self.needs_follow_cursor = true;
        self.layout_key = None;
        cx.emit(MultilineInputEvent::Changed);
        cx.notify();
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;

        if self.marked_range.is_some() {
            self.handle_marked_key(key, window, cx);
            return;
        }
        if mods.platform
            && !mods.control
            && !mods.alt
            && self.handle_platform_key(key, mods.shift, window, cx)
        {
            return;
        }
        self.handle_plain_key(key, mods, window, cx);
    }

    fn handle_marked_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if key == "escape" {
            if let Some(range) = self.marked_range.take() {
                let start = clamp_boundary(&self.value, range.start);
                let end = clamp_boundary(&self.value, range.end.max(start));
                self.value.replace_range(start..end, "");
                self.selected_range = start..start;
                self.needs_follow_cursor = true;
                self.layout_key = None;
            }
            window.notify_text_input_changed(&self.focus_handle);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
            cx.stop_propagation();
        } else if matches!(key, "enter" | "tab") {
            cx.stop_propagation();
        }
    }

    fn handle_platform_key(
        &mut self,
        key: &str,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        match key {
            "enter" if !extend => {
                cx.emit(MultilineInputEvent::Submit);
                cx.stop_propagation();
            }
            "left" | "right" => {
                let cursor = self.cursor_offset();
                let target = if key == "left" {
                    self.line_start(cursor)
                } else {
                    self.line_end(cursor)
                };
                self.preferred_x = None;
                self.move_to(target, extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "up" => {
                self.preferred_x = None;
                self.move_to(0, extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "down" => {
                self.preferred_x = None;
                self.move_to(self.value.len(), extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.notify();
                cx.stop_propagation();
            }
            "backspace" => {
                let cursor = self.cursor_offset();
                let start = self.line_start(cursor);
                if cursor > start {
                    self.record_undo_kind(EditKind::Delete);
                    self.replace_utf8_range(start..cursor, "");
                    window.notify_text_input_changed(&self.focus_handle);
                    window.notify_text_selection_changed(&self.focus_handle);
                    self.record_change(cx);
                }
                cx.stop_propagation();
            }
            _ => return false,
        }
        true
    }

    fn handle_plain_key(
        &mut self,
        key: &str,
        mods: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let extend = mods.shift;
        let word = mods.alt || mods.control;
        let mut content_changed = false;
        match key {
            "enter" => {
                self.record_undo();
                let range = self.selected_range.clone();
                self.replace_utf8_range(range, "\n");
                content_changed = true;
                cx.stop_propagation();
            }
            "tab" => {
                self.record_undo();
                let range = self.selected_range.clone();
                self.replace_utf8_range(range, "  ");
                content_changed = true;
                cx.stop_propagation();
            }
            "escape" => {
                cx.emit(MultilineInputEvent::Cancel);
                if let Some(handle) = &self.return_focus {
                    window.focus(handle, cx);
                }
                cx.stop_propagation();
                return;
            }
            "backspace" => {
                self.delete_backward(word);
                content_changed = true;
                cx.stop_propagation();
            }
            "delete" => {
                self.delete_forward();
                content_changed = true;
                cx.stop_propagation();
            }
            "left" => {
                if word {
                    self.move_word_left(extend);
                } else {
                    self.preferred_x = None;
                    self.move_left(extend);
                }
                window.notify_text_selection_changed(&self.focus_handle);
                cx.stop_propagation();
            }
            "right" => {
                if word {
                    self.move_word_right(extend);
                } else {
                    self.preferred_x = None;
                    self.move_right(extend);
                }
                window.notify_text_selection_changed(&self.focus_handle);
                cx.stop_propagation();
            }
            "up" => {
                self.move_vertical(false, extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.stop_propagation();
            }
            "down" => {
                self.move_vertical(true, extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.stop_propagation();
            }
            "home" => {
                let cursor = self.cursor_offset();
                self.preferred_x = None;
                self.move_to(self.line_start(cursor), extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.stop_propagation();
            }
            "end" => {
                let cursor = self.cursor_offset();
                self.preferred_x = None;
                self.move_to(self.line_end(cursor), extend);
                window.notify_text_selection_changed(&self.focus_handle);
                cx.stop_propagation();
            }
            _ => {}
        }
        if content_changed {
            window.notify_text_input_changed(&self.focus_handle);
            self.record_change(cx);
        } else if key.starts_with("arrow")
            || matches!(key, "left" | "right" | "up" | "down" | "home" | "end")
        {
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn ensure_layout(&mut self, window: &mut Window, theme: Theme) -> &[VisualLine] {
        let measured_width = self.viewport_width.get();
        let width = if measured_width > 16.0 {
            measured_width
        } else {
            300.0
        };
        let wrap_width = (width - PADDING_X * 2.0).max(40.0);
        let font_size_bits = f32::from(self.font_size).to_bits();
        let needs_relayout = match &self.layout_key {
            Some(cached) => {
                cached.value.as_str() != self.value.as_str()
                    || cached.wrap_width_bits != wrap_width.to_bits()
                    || cached.font_size_bits != font_size_bits
                    || cached.color != theme.text_primary
                    || cached.placeholder_color != theme.text_muted
                    || cached.marked_range != self.marked_range
            }
            None => true,
        };
        if needs_relayout {
            let font = window.text_style().font();
            self.lines = Rc::from(layout_visual_lines(
                window,
                &self.value,
                wrap_width,
                self.font_size,
                font.clone(),
                theme.text_primary,
                self.marked_range.as_ref(),
            ));
            self.placeholder_line = if self.value.is_empty() && !self.placeholder.is_empty() {
                let run = TextRun {
                    len: self.placeholder.len(),
                    font,
                    color: theme.text_muted,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                Some(Rc::new(window.text_system().shape_line(
                    self.placeholder.clone(),
                    self.font_size,
                    &[run],
                    None,
                )))
            } else {
                None
            };
            self.layout_key = Some(LayoutKey {
                value: self.value.clone(),
                wrap_width_bits: wrap_width.to_bits(),
                font_size_bits,
                color: theme.text_primary,
                placeholder_color: theme.text_muted,
                marked_range: self.marked_range.clone(),
            });
        }
        &self.lines
    }

    fn line_height(&self) -> f32 {
        f32::from(self.font_size) * 1.55
    }

    fn clamp_scroll(&mut self) {
        let content_height =
            f32_from_usize(self.lines.len()) * self.line_height() + PADDING_Y * 2.0;
        let max_scroll = (content_height - self.viewport_height.get()).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    fn follow_cursor(&mut self) {
        let cursor = self.cursor_offset();
        let line_index = self
            .lines
            .iter()
            .position(|line| cursor >= line.start && cursor <= line.end)
            .unwrap_or_else(|| self.lines.len().saturating_sub(1));
        let line_top = PADDING_Y + f32_from_usize(line_index) * self.line_height();
        let line_bottom = line_top + self.line_height();
        let viewport_height = self.viewport_height.get();
        if line_top < self.scroll_y {
            self.scroll_y = line_top;
        } else if line_bottom > self.scroll_y + viewport_height {
            self.scroll_y = line_bottom - viewport_height;
        }
        self.clamp_scroll();
    }

    fn move_to_position(&mut self, position: Point<Pixels>, extend: bool) {
        let geometry = self.geometry.get();
        let local_y = f32::from(position.y - geometry.top()) + self.scroll_y;
        let line_height = self.line_height();
        let line_index = floor_index((local_y - PADDING_Y).max(0.0) / line_height)
            .min(self.lines.len().saturating_sub(1));
        let local_x = (f32::from(position.x - geometry.left()) - PADDING_X).max(0.0);
        let Some(line) = self.lines.get(line_index) else {
            return;
        };
        let relative = line.shaped.closest_index_for_x(px(local_x));
        let index = clamp_boundary(&self.value, (line.start + relative).min(line.end));
        self.move_to(index, extend);
    }

    fn caret_blink_tick(&mut self, cx: &mut Context<'_, Self>) {
        if self.caret_blink_task.is_none() {
            self.caret_blink = true;
            self.caret_blink_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(530))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            this.caret_blink = !this.caret_blink;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        cx.stop_propagation();
        window.focus(&self.focus_handle, cx);
        if event.click_count >= 3 {
            self.select_all_text(cx);
        } else if event.click_count == 2 {
            self.move_to_position(event.position, false);
            let offset = self.cursor_offset();
            self.select_word_at(offset);
        } else if event.modifiers.shift {
            self.move_to_position(event.position, true);
        } else {
            self.preferred_x = None;
            self.move_to_position(event.position, false);
        }
        self.selection_drag = SelectionDrag::Active;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn on_mouse_down_out(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.focus_handle.is_focused(window) {
            return;
        }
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

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selection_drag != SelectionDrag::Active {
            return;
        }
        if !event.dragging() {
            self.selection_drag = SelectionDrag::Idle;
            cx.notify();
            return;
        }
        self.move_to_position(event.position, true);
        cx.notify();
    }

    fn on_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.selection_drag == SelectionDrag::Idle {
            return;
        }
        self.selection_drag = SelectionDrag::Idle;
        cx.notify();
    }
}

impl EventEmitter<MultilineInputEvent> for MultilineInput {}

impl Focusable for MultilineInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for MultilineInput {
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

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| utf8_range_to_utf16(&self.value, range.clone()))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) {
        self.marked_range = None;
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
            .map(|range| utf16_range_to_utf8(&self.value, range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        if self.marked_range.is_none() && !text.is_empty() {
            self.record_undo_kind(EditKind::Typing);
        }
        self.replace_utf8_range(range, text);
        window.notify_text_input_changed(&self.focus_handle);
        window.notify_text_selection_changed(&self.focus_handle);
        self.record_change(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range_utf16
            .map(|range| utf16_range_to_utf8(&self.value, range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let start = clamp_boundary(&self.value, range.start);
        let end = clamp_boundary(&self.value, range.end.max(start));
        if self.marked_range.is_none() && !(new_text.is_empty() && start == end) {
            self.record_undo();
        }
        self.value.replace_range(start..end, new_text);
        if new_text.is_empty() {
            self.marked_range = None;
            self.selected_range = start..start;
        } else {
            self.marked_range = Some(start..(start + new_text.len()));
            self.selected_range = new_selected_range_utf16.map_or_else(
                || (start + new_text.len())..(start + new_text.len()),
                |relative| {
                    let utf8 = utf16_range_to_utf8(new_text, relative);
                    (start + utf8.start)..(start + utf8.end)
                },
            );
        }
        self.selection_reversed = false;
        self.layout_key = None;
        window.notify_text_input_changed(&self.focus_handle);
        window.notify_text_selection_changed(&self.focus_handle);
        self.record_change(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = utf16_range_to_utf8(&self.value, range_utf16);
        let start_offset = clamp_boundary(&self.value, range.start);
        let end_offset = clamp_boundary(&self.value, range.end.max(start_offset));
        let line_index = self
            .lines
            .iter()
            .position(|line| start_offset >= line.start && start_offset <= line.end)
            .unwrap_or_else(|| self.lines.len().saturating_sub(1));
        let line_height = self.line_height();
        let (x_start, x_end) = self.lines.get(line_index).map_or_else(
            || {
                let left = element_bounds.left() + px(PADDING_X);
                (left, left + px(2.0))
            },
            |line| {
                let line_len = line.end.saturating_sub(line.start);
                let local_start = start_offset.saturating_sub(line.start).min(line_len);
                let local_end = end_offset.saturating_sub(line.start).min(line_len);
                let base = element_bounds.left() + px(PADDING_X);
                let x0 = base + line.shaped.x_for_index(local_start);
                let x1 = if local_end > local_start {
                    base + line.shaped.x_for_index(local_end)
                } else {
                    x0 + px(2.0)
                };
                (x0, x1.max(x0 + px(2.0)))
            },
        );
        let y = element_bounds.top() + px(PADDING_Y) + px(f32_from_usize(line_index) * line_height)
            - px(self.scroll_y);
        Some(Bounds::from_corners(
            point(x_start, y),
            point(x_end, y + px(line_height)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<usize> {
        let geometry = self.geometry.get();
        let local_y = f32::from(point.y - geometry.top()) + self.scroll_y;
        let line_index = floor_index((local_y - PADDING_Y).max(0.0) / self.line_height())
            .min(self.lines.len().saturating_sub(1));
        let line = self.lines.get(line_index)?;
        let local_x = (f32::from(point.x - geometry.left()) - PADDING_X).max(0.0);
        let relative = line.shaped.closest_index_for_x(px(local_x));
        Some(utf8_offset_to_utf16(
            &self.value,
            (line.start + relative).min(line.end),
        ))
    }
}

struct InputCanvasState {
    lines: Rc<[VisualLine]>,
    line_height: f32,
    scroll_y: f32,
    selection_drag: SelectionDrag,
    value_len: usize,
    cursor: usize,
    sel_start: usize,
    sel_end: usize,
    has_selection: bool,
    show_caret: bool,
    is_empty: bool,
    placeholder_line: Option<Rc<ShapedLine>>,
    focus_handle: FocusHandle,
    theme: Theme,
}

fn bind_input_actions(input: Div, cx: &mut Context<'_, MultilineInput>) -> Div {
    input
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(MultilineInput::on_mouse_down),
        )
        .on_mouse_down_out(cx.listener(MultilineInput::on_mouse_down_out))
        .on_key_down(cx.listener(MultilineInput::on_key_down))
        .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
            let delta = event.delta.pixel_delta(px(20.0));
            if delta.y == px(0.0) {
                return;
            }
            this.scroll_y -= f32::from(delta.y);
            this.clamp_scroll();
            cx.notify();
            cx.stop_propagation();
        }))
        .on_action(cx.listener(|this, _: &UndoAction, window, cx| {
            if this.marked_range.is_some() {
                return;
            }
            if this.undo() {
                window.notify_text_input_changed(&this.focus_handle);
                window.notify_text_selection_changed(&this.focus_handle);
                this.record_change(cx);
            }
        }))
        .on_action(cx.listener(|this, _: &RedoAction, window, cx| {
            if this.marked_range.is_some() {
                return;
            }
            if this.redo() {
                window.notify_text_input_changed(&this.focus_handle);
                window.notify_text_selection_changed(&this.focus_handle);
                this.record_change(cx);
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
                this.record_change(cx);
            }
        }))
        .on_action(cx.listener(|this, _: &PasteAction, window, cx| {
            if this.paste_clipboard(cx) {
                window.notify_text_input_changed(&this.focus_handle);
                window.notify_text_selection_changed(&this.focus_handle);
                this.record_change(cx);
            }
        }))
        .on_action(cx.listener(|this, _: &SelectAllAction, window, cx| {
            if this.marked_range.is_some() {
                return;
            }
            this.select_all_text(cx);
            window.notify_text_selection_changed(&this.focus_handle);
        }))
}

impl Render for MultilineInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        self.font_size = theme.font_px(13.0);
        let is_focused = self.focus_handle.is_focused(window);
        let is_active = is_focused && window.is_window_active();
        if is_active {
            self.caret_blink_tick(cx);
        } else {
            self.marked_range = None;
            self.caret_blink_task = None;
            self.caret_blink = true;
        }
        let _ = self.ensure_layout(window, theme);
        let lines = Rc::clone(&self.lines);
        let line_height = self.line_height();
        let value_len = self.value.len();
        let cursor = self.cursor_offset();
        let sel_start = clamp_boundary(&self.value, self.selected_range.start);
        let sel_end = clamp_boundary(&self.value, self.selected_range.end.max(sel_start));
        let has_selection = sel_start < sel_end;
        let show_caret = is_active && self.caret_blink && !has_selection;
        let is_empty = self.value.is_empty();
        let placeholder_line = self.placeholder_line.clone();
        self.clamp_scroll();
        if self.needs_follow_cursor {
            self.follow_cursor();
            self.needs_follow_cursor = false;
        }
        let state = InputCanvasState {
            lines,
            line_height,
            scroll_y: self.scroll_y,
            selection_drag: self.selection_drag,
            value_len,
            cursor,
            sel_start,
            sel_end,
            has_selection,
            show_caret,
            is_empty,
            placeholder_line,
            focus_handle: self.focus_handle.clone(),
            theme,
        };
        let input = bind_input_actions(
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .track_focus(&self.focus_handle)
                .cursor_text(),
            cx,
        );
        input.child(render_input_canvas(
            state,
            cx.entity(),
            Rc::clone(&self.viewport_width),
            Rc::clone(&self.viewport_height),
            Rc::clone(&self.geometry),
        ))
    }
}

fn render_input_canvas(
    state: InputCanvasState,
    entity: gpui::Entity<MultilineInput>,
    viewport_width: Rc<Cell<f32>>,
    viewport_height: Rc<Cell<f32>>,
    geometry: Rc<Cell<Bounds<Pixels>>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            geometry.set(bounds);
            viewport_width.set(f32::from(bounds.size.width));
            viewport_height.set(f32::from(bounds.size.height));
            let line_height_px = px(state.line_height);
            window.handle_input(
                &state.focus_handle,
                ElementInputHandler::new(bounds, entity.clone()),
                cx,
            );
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                if state.is_empty
                    && let Some(line) = state.placeholder_line.as_ref()
                {
                    let origin = point(bounds.left() + px(PADDING_X), bounds.top() + px(PADDING_Y));
                    let _ = line.paint(
                        origin,
                        line_height_px,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                for (index, line) in state.lines.iter().enumerate() {
                    let y = bounds.top()
                        + px(PADDING_Y)
                        + px(f32_from_usize(index) * state.line_height)
                        - px(state.scroll_y);
                    if y + line_height_px < bounds.top() || y > bounds.bottom() {
                        continue;
                    }
                    let origin = point(bounds.left() + px(PADDING_X), y);
                    if state.has_selection {
                        paint_selection_segment(
                            window,
                            line,
                            origin,
                            line_height_px,
                            state.sel_start,
                            state.sel_end,
                            state.theme,
                        );
                    }
                    let _ = line.shaped.paint(
                        origin,
                        line_height_px,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                if state.show_caret && state.cursor <= state.value_len {
                    paint_caret(window, &state, bounds, line_height_px);
                }
            });
            if state.selection_drag == SelectionDrag::Active {
                let weak_move = entity.downgrade();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let _ = weak_move.update(cx, |this, cx| {
                        this.on_mouse_move(event, window, cx);
                    });
                });
                let weak_up = entity.downgrade();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let _ = weak_up.update(cx, |this, cx| {
                        this.on_mouse_up(event, window, cx);
                    });
                });
            }
        },
    )
    .size_full()
}

fn paint_selection_segment(
    window: &mut Window,
    line: &VisualLine,
    origin: Point<Pixels>,
    line_height_px: Pixels,
    sel_start: usize,
    sel_end: usize,
    theme: Theme,
) {
    let segment_start = sel_start.max(line.start);
    let segment_end = sel_end.min(line.end);
    if segment_start < segment_end && line.end > line.start {
        let local_start = segment_start - line.start;
        let local_end = segment_end - line.start;
        let x1 = origin.x + line.shaped.x_for_index(local_start);
        let x2 = origin.x + line.shaped.x_for_index(local_end);
        window.paint_quad(fill(
            Bounds::from_corners(
                point(x1, origin.y + px(2.0)),
                point(x2.max(x1 + px(4.0)), origin.y + line_height_px),
            ),
            theme.accent.opacity(0.28),
        ));
    }
}

fn paint_caret(
    window: &mut Window,
    state: &InputCanvasState,
    bounds: Bounds<Pixels>,
    line_height_px: Pixels,
) {
    let lines = &state.lines;
    let line_index = lines
        .iter()
        .position(|line| state.cursor >= line.start && state.cursor <= line.end)
        .unwrap_or_else(|| lines.len().saturating_sub(1));
    let Some(line) = lines.get(line_index) else {
        return;
    };
    let local = state
        .cursor
        .saturating_sub(line.start)
        .min(line.end.saturating_sub(line.start));
    let x = bounds.left() + px(PADDING_X) + line.shaped.x_for_index(local);
    let y = bounds.top() + px(PADDING_Y) + px(f32_from_usize(line_index) * state.line_height)
        - px(state.scroll_y);
    window.paint_quad(fill(
        Bounds::from_corners(
            point(x, y + px(2.0)),
            point(x + px(1.5), y + line_height_px - px(2.0)),
        ),
        state.theme.accent,
    ));
}

fn shape_line_with_run(
    window: &mut Window,
    text: &str,
    text_offset: usize,
    font_size: Pixels,
    base_run: &TextRun,
    marked_range: Option<&Range<usize>>,
) -> ShapedLine {
    let mut runs = Vec::new();
    let text_end = text_offset + text.len();
    if let Some(marked) = marked_range
        && marked.start < text_end
        && marked.end > text_offset
        && !text.is_empty()
    {
        let local_start = clamp_boundary(
            text,
            marked.start.saturating_sub(text_offset).min(text.len()),
        );
        let local_end =
            clamp_boundary(text, marked.end.saturating_sub(text_offset).min(text.len()));
        if local_start > 0 {
            runs.push(TextRun {
                len: local_start,
                ..base_run.clone()
            });
        }
        if local_end > local_start {
            runs.push(TextRun {
                len: local_end - local_start,
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(base_run.color),
                    wavy: false,
                }),
                ..base_run.clone()
            });
        }
        if local_end < text.len() {
            runs.push(TextRun {
                len: text.len() - local_end,
                ..base_run.clone()
            });
        }
    } else {
        runs.push(TextRun {
            len: text.len(),
            ..base_run.clone()
        });
    }
    window
        .text_system()
        .shape_line(SharedString::from(text.to_string()), font_size, &runs, None)
}

fn wrap_split(remaining: &str, shaped: &ShapedLine, wrap_width: f32) -> usize {
    wrap_split_by_width(remaining, wrap_width, |boundary| {
        f32::from(shaped.x_for_index(boundary))
    })
}

fn wrap_split_by_width(
    remaining: &str,
    wrap_width: f32,
    mut x_at: impl FnMut(usize) -> f32,
) -> usize {
    let mut last_fit = None;
    for (index, grapheme) in remaining.grapheme_indices(true) {
        let boundary = index + grapheme.len();
        if boundary == remaining.len() {
            continue;
        }
        if x_at(boundary) <= wrap_width {
            last_fit = Some(boundary);
        } else {
            break;
        }
    }
    last_fit.unwrap_or_else(|| {
        remaining
            .graphemes(true)
            .next()
            .map_or(remaining.len(), str::len)
    })
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn prev_word_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_boundary(text, offset);
    if offset == 0 {
        return 0;
    }
    let mut iter = text[..offset].char_indices().rev().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            iter.next();
        } else {
            break;
        }
    }
    let Some(&(last_idx, first_ch)) = iter.peek() else {
        return 0;
    };
    let target_is_word = is_word_char(first_ch);
    let mut boundary = last_idx;
    for (idx, ch) in iter {
        if is_word_char(ch) == target_is_word && !ch.is_whitespace() {
            boundary = idx;
        } else {
            break;
        }
    }
    boundary
}

fn next_word_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_boundary(text, offset);
    if offset >= text.len() {
        return text.len();
    }
    let mut iter = text[offset..].char_indices().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            iter.next();
        } else {
            break;
        }
    }
    let Some(&(_, first_ch)) = iter.peek() else {
        return text.len();
    };
    let target_is_word = is_word_char(first_ch);
    for (rel, ch) in iter {
        if is_word_char(ch) != target_is_word || ch.is_whitespace() {
            return offset + rel;
        }
    }
    text.len()
}

fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    let offset = clamp_boundary(text, offset);
    if text.is_empty() {
        return 0..0;
    }
    let probe = if offset < text.len() {
        offset
    } else {
        prev_char_boundary(text, offset)
    };
    let Some(ch) = text[probe..].chars().next() else {
        return offset..offset;
    };
    let kind = if ch.is_whitespace() {
        0
    } else if is_word_char(ch) {
        1
    } else {
        2
    };
    let matches_kind = |c: char| match kind {
        0 => c.is_whitespace(),
        1 => is_word_char(c),
        _ => !c.is_whitespace() && !is_word_char(c),
    };
    let mut start = probe;
    for (idx, c) in text[..probe].char_indices().rev() {
        if matches_kind(c) {
            start = idx;
        } else {
            break;
        }
    }
    let mut end = probe + ch.len_utf8();
    for (rel, c) in text[end..].char_indices() {
        if matches_kind(c) {
            end = probe + ch.len_utf8() + rel + c.len_utf8();
        } else {
            break;
        }
    }
    start..end
}

fn layout_visual_lines(
    window: &mut Window,
    value: &str,
    wrap_width: f32,
    font_size: Pixels,
    font: gpui::Font,
    color: Hsla,
    marked_range: Option<&Range<usize>>,
) -> Vec<VisualLine> {
    let base_run = TextRun {
        len: 0,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut visual_lines: Vec<VisualLine> = Vec::new();
    let mut offset = 0usize;
    for logical in value.split('\n') {
        let line_len = logical.len();
        let mut remaining = logical;
        let mut remaining_offset = offset;
        if remaining.is_empty() {
            visual_lines.push(VisualLine {
                start: remaining_offset,
                end: remaining_offset,
                shaped: shape_line_with_run(
                    window,
                    "",
                    remaining_offset,
                    font_size,
                    &base_run,
                    marked_range,
                ),
            });
        } else {
            let mut shaped = shape_line_with_run(
                window,
                remaining,
                remaining_offset,
                font_size,
                &base_run,
                marked_range,
            );
            while !remaining.is_empty() {
                if f32::from(shaped.width()) <= wrap_width {
                    visual_lines.push(VisualLine {
                        start: remaining_offset,
                        end: remaining_offset + remaining.len(),
                        shaped,
                    });
                    break;
                }
                let split = wrap_split(remaining, &shaped, wrap_width);
                let (head, tail) = shaped.split_at(split);
                visual_lines.push(VisualLine {
                    start: remaining_offset,
                    end: remaining_offset + split,
                    shaped: head,
                });
                remaining_offset += split;
                remaining = &remaining[split..];
                if remaining.is_empty() {
                    break;
                }
                shaped = tail;
            }
        }
        offset += line_len + 1;
    }
    if visual_lines.is_empty() {
        visual_lines.push(VisualLine {
            start: 0,
            end: 0,
            shaped: shape_line_with_run(window, "", 0, font_size, &base_run, marked_range),
        });
    }
    visual_lines
}

#[allow(clippy::cast_precision_loss)]
fn f32_from_usize(value: usize) -> f32 {
    value as f32
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn floor_index(value: f32) -> usize {
    value.max(0.0).floor() as usize
}

fn clamp_boundary(value: &str, index: usize) -> usize {
    let mut index = index.min(value.len());
    while index > 0 && !value.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn prev_char_boundary(value: &str, index: usize) -> usize {
    let index = clamp_boundary(value, index);
    value[..index]
        .char_indices()
        .next_back()
        .map_or(0, |(offset, _)| offset)
}

fn next_char_boundary(value: &str, index: usize) -> usize {
    let index = clamp_boundary(value, index);
    if index >= value.len() {
        return value.len();
    }
    let ch_len = value[index..].chars().next().map_or(0, char::len_utf8);
    index + ch_len
}

fn utf16_range_to_utf8(value: &str, range: Range<usize>) -> Range<usize> {
    let mut utf16_offset = 0usize;
    let mut start = None;
    let mut end = None;
    for (byte_offset, ch) in value.char_indices() {
        if start.is_none() && utf16_offset >= range.start {
            start = Some(byte_offset);
        }
        if end.is_none() && utf16_offset >= range.end {
            end = Some(byte_offset);
        }
        utf16_offset += ch.len_utf16();
    }
    let start = start.unwrap_or(value.len());
    let end = end.unwrap_or(value.len()).max(start);
    start..end
}

fn utf8_range_to_utf16(value: &str, range: Range<usize>) -> Range<usize> {
    let start = clamp_boundary(value, range.start);
    let end = clamp_boundary(value, range.end.max(start));
    let start_utf16 = value[..start].encode_utf16().count();
    let end_utf16 = value[..end].encode_utf16().count();
    start_utf16..end_utf16
}

fn utf8_offset_to_utf16(value: &str, byte_index: usize) -> usize {
    let index = clamp_boundary(value, byte_index);
    value[..index].encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::{
        f32_from_usize, floor_index, next_char_boundary, prev_char_boundary, utf8_range_to_utf16,
        utf16_range_to_utf8, wrap_split_by_width,
    };

    #[test]
    fn boundary_helpers_handle_cjk() {
        let text = "你好a";
        assert_eq!(next_char_boundary(text, 0), 3);
        assert_eq!(prev_char_boundary(text, 3), 0);
        assert_eq!(utf8_range_to_utf16(text, 0..3), 0..1);
        assert_eq!(utf16_range_to_utf8(text, 0..1), 0..3);
    }

    #[test]
    fn index_helpers_are_saturating_and_monotonic() {
        assert_eq!(f32_from_usize(0), 0.0);
        assert_eq!(f32_from_usize(12), 12.0);
        assert_eq!(floor_index(-1.0), 0);
        assert_eq!(floor_index(3.9), 3);
    }

    #[test]
    fn wrap_split_returns_last_fitting_grapheme_and_never_splits_zwj_emoji() {
        // Each character is 10px wide; wrap_width = 25px should break at 2 chars (20px), not 3 (30px).
        let text = "abcde";
        let split = wrap_split_by_width(text, 25.0, |b| f32_from_usize(b) * 10.0);
        assert_eq!(split, 2);

        // Single character wider than wrap_width still advances by one full grapheme.
        let split_single = wrap_split_by_width("你a", 5.0, |b| f32_from_usize(b) * 10.0);
        assert_eq!(split_single, "你".len());

        // ZWJ emoji family cluster must not be split in the middle.
        let family = "👨\u{200d}👩\u{200d}👧x";
        let family_len = family.len() - 1;
        let split_emoji = wrap_split_by_width(family, 5.0, |_| 20.0);
        assert_eq!(split_emoji, family_len);
    }
}
