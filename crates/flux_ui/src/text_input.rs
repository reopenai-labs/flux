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
/// copy/cut/paste, and `Cmd+A` select-all support.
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

    fn delete_selection_or_prev_char(&mut self) {
        if !self.selected_range.is_empty() {
            let range = self.selected_range.clone();
            self.value.replace_range(range.clone(), "");
            self.selected_range = range.start..range.start;
            self.selection_reversed = false;
            self.marked_range = None;
            return;
        }
        let cursor = self.cursor_offset();
        if cursor > 0 {
            let prev = prev_char_boundary(&self.value, cursor);
            self.value.replace_range(prev..cursor, "");
            self.selected_range = prev..prev;
            self.selection_reversed = false;
            self.marked_range = None;
        }
    }

    fn delete_selection_or_next_char(&mut self) {
        if !self.selected_range.is_empty() {
            let range = self.selected_range.clone();
            self.value.replace_range(range.clone(), "");
            self.selected_range = range.start..range.start;
            self.selection_reversed = false;
            self.marked_range = None;
            return;
        }
        let cursor = self.cursor_offset();
        if cursor < self.value.len() {
            let next = next_char_boundary(&self.value, cursor);
            self.value.replace_range(cursor..next, "");
            self.selected_range = cursor..cursor;
            self.selection_reversed = false;
            self.marked_range = None;
        }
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
                _ => return,
            }
        }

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
                self.delete_selection_or_prev_char();
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                self.delete_selection_or_next_char();
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                let target = if !mods.shift && !self.selected_range.is_empty() {
                    self.selected_range.start
                } else {
                    prev_char_boundary(&self.value, self.cursor_offset())
                };
                self.move_to(target, mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                let target = if !mods.shift && !self.selected_range.is_empty() {
                    self.selected_range.end
                } else {
                    next_char_boundary(&self.value, self.cursor_offset())
                };
                self.move_to(target, mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.move_to(0, mods.shift);
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.move_to(self.value.len(), mods.shift);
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
    use super::{dedup_delimited_input, utf8_range_to_utf16, utf16_range_to_utf8};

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
}
