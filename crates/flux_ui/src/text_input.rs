use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render,
    SharedString, TextRun, UTF16Selection, Window, canvas, div, prelude::*, px,
};

use crate::Theme;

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
}

/// Full-featured single-line text input with macOS IME, uppercase, selection,
/// copy/cut/paste, `Cmd+A` select-all, and standard macOS caret/selection
/// shortcuts (`Shift+Arrow`, `Option/Ctrl+Arrow`, `Cmd+Arrow`, word deletion,
/// and Emacs-style Control bindings).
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
    /// When `true`, automatically deduplicates comma/delimiter-separated names right inside the input.
    dedup_delimited: bool,
    /// Horizontal scroll offset (in logical px) so the visible text always follows the caret.
    scroll_x: f32,
    /// Last measured outer width of the input box (in logical px).
    last_viewport_width: Rc<Cell<f32>>,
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
            dedup_delimited: false,
            scroll_x: 0.0,
            last_viewport_width: Rc::new(Cell::new(0.0)),
        }
    }

    /// Creates a border-flush `TextInput` styled for direct in-cell editing.
    pub fn new_in_cell(placeholder: impl Into<SharedString>, cx: &mut Context<'_, Self>) -> Self {
        let mut input = Self::new(placeholder, cx);
        input.in_cell = true;
        input
    }

    /// Enables live deduplication of comma/delimiter-separated items inside this input.
    pub fn set_dedup_delimited(&mut self, enabled: bool) {
        self.dedup_delimited = enabled;
    }

    /// Returns the current text value.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Replaces the current text value, placing the caret at the end.
    pub fn set_value(&mut self, value: impl Into<String>, cx: &mut Context<'_, Self>) {
        self.value = value.into();
        let len = self.value.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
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
    }

    fn select_all(&mut self) {
        self.selected_range = 0..self.value.len();
        self.selection_reversed = false;
        self.marked_range = None;
    }

    fn delete_range(&mut self, range: Range<usize>) {
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        if start >= end {
            return;
        }
        self.value.replace_range(start..end, "");
        self.selected_range = start..start;
        self.selection_reversed = false;
        self.marked_range = None;
    }

    fn delete_selection(&mut self) -> bool {
        if self.selected_range.is_empty() {
            return false;
        }
        self.delete_range(self.selected_range.clone());
        true
    }

    fn delete_selection_or_prev_char(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor > 0 {
            let prev = prev_char_boundary(&self.value, cursor);
            self.delete_range(prev..cursor);
        }
    }

    fn delete_selection_or_next_char(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor < self.value.len() {
            let next = next_char_boundary(&self.value, cursor);
            self.delete_range(cursor..next);
        }
    }

    fn delete_prev_word(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        let target = prev_word_boundary(&self.value, cursor);
        if target < cursor {
            self.delete_range(target..cursor);
        }
    }

    fn delete_next_word(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        let target = next_word_boundary(&self.value, cursor);
        if target > cursor {
            self.delete_range(cursor..target);
        }
    }

    fn delete_to_start(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor > 0 {
            self.delete_range(0..cursor);
        }
    }

    fn delete_to_end(&mut self) {
        if self.delete_selection() {
            return;
        }
        let cursor = self.cursor_offset();
        if cursor < self.value.len() {
            self.delete_range(cursor..self.value.len());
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

    fn replace_utf8_range(&mut self, range: Range<usize>, text: &str) {
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        let sanitized = text.replace(['\r', '\n'], " ");
        self.value.replace_range(start..end, &sanitized);
        let new_cursor = start + sanitized.len();
        self.selected_range = new_cursor..new_cursor;
        self.selection_reversed = false;
        self.marked_range = None;

        if self.dedup_delimited && contains_list_delimiter(&sanitized) {
            let deduped = dedup_delimited_input(&self.value);
            if deduped != self.value {
                let len = deduped.len();
                self.value = deduped;
                self.selected_range = len..len;
                self.selection_reversed = false;
            }
        }
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let extend = mods.shift;

        if mods.platform {
            match key {
                "a" => {
                    self.select_all();
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "c" => {
                    if !self.selected_range.is_empty()
                        && let Some(slice) = self.value.get(self.selected_range.clone())
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(slice.to_string()));
                    }
                    cx.stop_propagation();
                    return;
                }
                "x" => {
                    if !self.selected_range.is_empty()
                        && let Some(slice) = self.value.get(self.selected_range.clone())
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(slice.to_string()));
                        self.delete_selection_or_prev_char();
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        let target = self
                            .marked_range
                            .clone()
                            .unwrap_or_else(|| self.selected_range.clone());
                        self.replace_utf8_range(target, &text);
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                "left" | "up" | "home" => {
                    self.move_to(0, extend);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "right" | "down" | "end" => {
                    self.move_to(self.value.len(), extend);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    self.delete_to_start();
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "delete" => {
                    self.delete_to_end();
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
        }

        // Emacs-style Control shortcuts that macOS text fields support.
        if mods.control {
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
                    true
                }
                "h" => {
                    self.delete_selection_or_prev_char();
                    true
                }
                "k" => {
                    self.delete_to_end();
                    true
                }
                _ => false,
            };
            if handled {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        let word_modifier = mods.alt || mods.control;
        match key {
            "enter" => {
                if self.marked_range.is_none() {
                    cx.emit(TextInputEvent::Submit);
                    cx.stop_propagation();
                }
            }
            "tab" => {
                if self.marked_range.is_none() {
                    if mods.shift {
                        cx.emit(TextInputEvent::PrevField);
                    } else {
                        cx.emit(TextInputEvent::NextField);
                    }
                    cx.stop_propagation();
                }
            }
            "escape" => {
                if self.marked_range.is_some() {
                    self.marked_range = None;
                    cx.notify();
                } else {
                    cx.emit(TextInputEvent::Cancel);
                }
                cx.stop_propagation();
            }
            "backspace" => {
                if word_modifier {
                    self.delete_prev_word();
                } else {
                    self.delete_selection_or_prev_char();
                }
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                if word_modifier {
                    self.delete_next_word();
                } else {
                    self.delete_selection_or_next_char();
                }
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                if word_modifier {
                    self.move_word_left(extend);
                } else {
                    self.move_left(extend);
                }
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                if word_modifier {
                    self.move_word_right(extend);
                } else {
                    self.move_right(extend);
                }
                cx.notify();
                cx.stop_propagation();
            }
            "up" | "home" => {
                self.move_to(0, extend);
                cx.notify();
                cx.stop_propagation();
            }
            "down" | "end" => {
                self.move_to(self.value.len(), extend);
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
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&self.value, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        self.replace_utf8_range(range, text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range_utf16
            .map(|r| utf16_range_to_utf8(&self.value, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let start = clamp_char_boundary(&self.value, range.start);
        let end = clamp_char_boundary(&self.value, range.end.max(start));
        self.value.replace_range(start..end, new_text);

        if new_text.is_empty() {
            self.marked_range = None;
            self.selected_range = start..start;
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
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<usize> {
        Some(utf8_offset_to_utf16(&self.value, self.value.len()))
    }
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let theme = *cx.global::<Theme>();
        let is_focused = self.focus_handle.is_focused(window);
        let is_empty = self.value.is_empty();
        let focus_handle = self.focus_handle.clone();
        let entity = cx.entity();

        let border_color = if is_focused {
            theme.accent
        } else {
            theme.border
        };

        let sel_start = clamp_char_boundary(&self.value, self.selected_range.start);
        let sel_end = clamp_char_boundary(&self.value, self.selected_range.end.max(sel_start));
        let before = self.value[..sel_start].to_string();
        let selected = self.value[sel_start..sel_end].to_string();
        let after = self.value[sel_end..].to_string();
        let has_selection = sel_start < sel_end;
        let font_size = if self.in_cell { px(12.5) } else { px(13.0) };

        let measured_viewport = self.last_viewport_width.get();
        if is_empty {
            self.scroll_x = 0.0;
        } else if measured_viewport > 16.0 {
            let inner_w = (measured_viewport - 16.0).max(20.0);
            let font = window.text_style().font();
            let run = TextRun {
                len: self.value.len(),
                font,
                color: theme.text_primary,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped =
                window
                    .text_system()
                    .shape_line(self.value.clone().into(), font_size, &[run], None);
            let cursor_idx = clamp_char_boundary(&self.value, self.cursor_offset());
            let cursor_x = f32::from(shaped.x_for_index(cursor_idx));
            let total_w = f32::from(shaped.width);

            if cursor_x - self.scroll_x > inner_w - 4.0 {
                self.scroll_x = cursor_x - (inner_w - 4.0);
            } else if cursor_x - self.scroll_x < 0.0 {
                self.scroll_x = cursor_x;
            }
            let max_scroll = (total_w - inner_w + 6.0).max(0.0);
            self.scroll_x = self.scroll_x.clamp(0.0, max_scroll);
        }

        let scroll_offset = self.scroll_x;
        let viewport_cell = Rc::clone(&self.last_viewport_width);

        div()
            .relative()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .h(if self.in_cell { px(32.0) } else { px(28.0) })
            .px_2()
            .flex()
            .items_center()
            .rounded(if self.in_cell { px(4.0) } else { px(7.0) })
            .bg(theme.surface)
            .border_1()
            .border_color(border_color)
            .text_size(font_size)
            .overflow_hidden()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        viewport_cell.set(f32::from(bounds.size.width));
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(if is_empty {
                div()
                    .flex()
                    .items_center()
                    .text_color(theme.text_muted)
                    .when(is_focused, |el| {
                        el.child(div().w(px(1.5)).h(px(15.0)).mr_0p5().bg(theme.accent))
                    })
                    .child(self.placeholder.clone())
            } else {
                div()
                    .ml(px(-scroll_offset))
                    .flex()
                    .items_center()
                    .text_color(theme.text_primary)
                    .whitespace_nowrap()
                    .when(!before.is_empty(), |el| el.child(before))
                    .when(is_focused && !has_selection, |el| {
                        el.child(div().w(px(1.5)).h(px(15.0)).bg(theme.accent))
                    })
                    .when(has_selection, |el| {
                        el.child(
                            div()
                                .rounded(px(2.0))
                                .bg(theme.accent.opacity(0.28))
                                .child(selected),
                        )
                    })
                    .when(!after.is_empty(), |el| el.child(after))
            })
    }
}

fn contains_list_delimiter(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, ',' | '，' | '、' | ';' | '；'))
}

/// Deduplicates comma/delimiter-separated names in place while preserving trailing `, `
/// if the user just typed a separator.
fn dedup_delimited_input(raw: &str) -> String {
    let trimmed_end = raw.trim_end();
    let has_trailing_delim = trimmed_end
        .chars()
        .last()
        .is_some_and(|c| matches!(c, ',' | '，' | '、' | ';' | '；'));
    let items = flux_core::parse_assignees(raw);
    if items.is_empty() {
        return String::new();
    }
    let joined = items.join(", ");
    if has_trailing_delim {
        format!("{joined}, ")
    } else {
        joined
    }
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
        TextInput, dedup_delimited_input, next_word_boundary, prev_word_boundary,
        utf8_range_to_utf16, utf16_range_to_utf8,
    };
    use crate::Theme;
    use gpui::{
        Context, Entity, Focusable, IntoElement, Render, TestAppContext, VisualTestContext, Window,
        div, prelude::*,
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
        cx.update(|cx| cx.set_global(Theme::light()));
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
    fn dedup_delimited_input_removes_duplicates_and_keeps_trailing_comma() {
        assert_eq!(dedup_delimited_input("张三, 张三,"), "张三, ");
        assert_eq!(dedup_delimited_input("Alice, Bob, alice"), "Alice, Bob");
        assert_eq!(dedup_delimited_input("张三、李四，张三，"), "张三, 李四, ");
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
}
