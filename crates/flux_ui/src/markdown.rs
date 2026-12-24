use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use flux_core::{ProjectId, TaskId, fnv1a_64, validate_external_url};
use gpui::{Context, Div, FontWeight, MouseButton, SharedString, div, prelude::*, px};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::Theme;
use crate::workspace::WorkspaceView;

const MARKDOWN_CACHE_CAPACITY: usize = 512;

/// Identity of a Markdown document for cache lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MarkdownEntityKey {
    Project(ProjectId),
    Task(TaskId),
}

/// A task-list checkbox marker discovered in the Markdown source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChecklistMarker {
    pub(crate) byte_range: Range<usize>,
    pub(crate) checked: bool,
}

/// Parsed inline Markdown node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Inline {
    Text(String),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strikethrough(Vec<Inline>),
    Code(String),
    Link { inlines: Vec<Inline>, url: String },
}

/// Parsed block Markdown node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    Heading {
        level: u8,
        inlines: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    ListItem {
        marker: Option<String>,
        indent: u8,
        inlines: Vec<Inline>,
        checkbox: Option<ChecklistMarker>,
    },
    Code {
        language: Option<String>,
        text: String,
    },
    Quote(Vec<Inline>),
    Rule,
}

#[derive(Debug, Clone)]
pub(crate) struct CachedMarkdown {
    pub(crate) blocks: Vec<Block>,
    pub(crate) first_line: SharedString,
    #[allow(dead_code)]
    pub(crate) preview: SharedString,
}

type CacheKey = (MarkdownEntityKey, u64);

struct CacheEntry {
    doc: Rc<CachedMarkdown>,
    last_used: u64,
}

/// Bounded O(1)-hit, O(1)-eviction cache of parsed Markdown documents and plain-text summaries.
#[derive(Default)]
pub(crate) struct MarkdownCache {
    entries: RefCell<HashMap<CacheKey, CacheEntry>>,
    order: RefCell<VecDeque<(CacheKey, u64)>>,
    access_tick: Cell<u64>,
}

impl MarkdownCache {
    pub(crate) fn clear(&mut self) {
        self.entries.borrow_mut().clear();
        self.order.borrow_mut().clear();
        self.access_tick.set(0);
    }

    fn next_tick(&self) -> u64 {
        let next = self.access_tick.get().wrapping_add(1);
        self.access_tick.set(next);
        next
    }

    pub(crate) fn get_or_parse(
        &self,
        entity: MarkdownEntityKey,
        source: &str,
    ) -> Rc<CachedMarkdown> {
        let hash = fnv1a_64(source.as_bytes());
        let key = (entity, hash);
        {
            let mut entries = self.entries.borrow_mut();
            let hit = if let Some(entry) = entries.get_mut(&key) {
                let tick = self.next_tick();
                entry.last_used = tick;
                Some((Rc::clone(&entry.doc), tick))
            } else {
                None
            };
            if let Some((doc, tick)) = hit {
                let mut order = self.order.borrow_mut();
                order.push_back((key, tick));
                if order.len() > MARKDOWN_CACHE_CAPACITY * 4 {
                    order.retain(|(k, t)| entries.get(k).is_some_and(|e| e.last_used == *t));
                }
                return doc;
            }
        }
        let doc = Rc::new(parse_markdown(source));
        let tick = self.next_tick();
        let mut entries = self.entries.borrow_mut();
        let mut order = self.order.borrow_mut();
        while entries.len() >= MARKDOWN_CACHE_CAPACITY {
            let Some((oldest_key, queued_tick)) = order.pop_front() else {
                entries.clear();
                break;
            };
            if entries
                .get(&oldest_key)
                .is_some_and(|entry| entry.last_used == queued_tick)
            {
                entries.remove(&oldest_key);
            }
        }
        entries.insert(
            key,
            CacheEntry {
                doc: Rc::clone(&doc),
                last_used: tick,
            },
        );
        order.push_back((key, tick));
        doc
    }

    #[allow(dead_code)]
    pub(crate) fn get_or_parse_preview(
        &self,
        entity: MarkdownEntityKey,
        source: &str,
    ) -> SharedString {
        self.get_or_parse(entity, source).preview.clone()
    }
}

pub(crate) fn parse_markdown(source: &str) -> CachedMarkdown {
    let options = Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let parser = Parser::new_ext(source, options).into_offset_iter();
    let blocks = build_blocks(source, parser);
    let lines = plain_text_lines(&blocks);
    let first_line = lines
        .iter()
        .find(|line| !line.trim().is_empty())
        .cloned()
        .unwrap_or_default();
    let preview = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    CachedMarkdown {
        blocks,
        first_line: first_line.into(),
        preview: preview.into(),
    }
}

struct InlineCollector {
    out: Vec<Inline>,
    stack: Vec<WrapState>,
}

struct WrapState {
    kind: WrapKind,
    items: Vec<Inline>,
}

enum WrapKind {
    Strong,
    Emphasis,
    Strikethrough,
    Link(String),
}

impl InlineCollector {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            stack: Vec::new(),
        }
    }

    fn push(&mut self, inline: Inline) {
        if let Some(top) = self.stack.last_mut() {
            top.items.push(inline);
        } else {
            self.out.push(inline);
        }
    }

    fn push_text(&mut self, text: &str) {
        if !text.is_empty() {
            self.push(Inline::Text(text.to_string()));
        }
    }

    fn push_code(&mut self, code: &str) {
        self.push(Inline::Code(code.to_string()));
    }

    fn start(&mut self, kind: WrapKind) {
        self.stack.push(WrapState {
            kind,
            items: Vec::new(),
        });
    }

    fn end(&mut self, matches: impl Fn(&WrapKind) -> bool) {
        let Some(position) = self.stack.iter().rposition(|state| matches(&state.kind)) else {
            return;
        };
        while self.stack.len() > position {
            let Some(state) = self.stack.pop() else {
                break;
            };
            let wrapped = match state.kind {
                WrapKind::Strong => Inline::Strong(state.items),
                WrapKind::Emphasis => Inline::Emphasis(state.items),
                WrapKind::Strikethrough => Inline::Strikethrough(state.items),
                WrapKind::Link(url) => Inline::Link {
                    inlines: state.items,
                    url,
                },
            };
            if let Some(parent) = self.stack.last_mut() {
                parent.items.push(wrapped);
            } else {
                self.out.push(wrapped);
            }
        }
    }

    fn finish(mut self) -> Vec<Inline> {
        while let Some(state) = self.stack.pop() {
            let wrapped = match state.kind {
                WrapKind::Strong => Inline::Strong(state.items),
                WrapKind::Emphasis => Inline::Emphasis(state.items),
                WrapKind::Strikethrough => Inline::Strikethrough(state.items),
                WrapKind::Link(url) => Inline::Link {
                    inlines: state.items,
                    url,
                },
            };
            if let Some(parent) = self.stack.last_mut() {
                parent.items.push(wrapped);
            } else {
                self.out.push(wrapped);
            }
        }
        self.out
    }
}

struct ItemBuilder {
    marker: Option<String>,
    indent: u8,
    inlines: InlineCollector,
    checkbox: Option<ChecklistMarker>,
}

enum CurrentBlock {
    Paragraph(InlineCollector),
    Heading { level: u8, inlines: InlineCollector },
    Item(ItemBuilder),
}

struct ListState {
    ordered: bool,
    next_number: u64,
}

struct BlockBuilder<'a> {
    source: &'a str,
    blocks: Vec<Block>,
    current: Option<CurrentBlock>,
    lists: Vec<ListState>,
    quote_depth: usize,
    code_block: Option<(Option<String>, String)>,
}

impl<'a> BlockBuilder<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            blocks: Vec::new(),
            current: None,
            lists: Vec::new(),
            quote_depth: 0,
            code_block: None,
        }
    }

    fn finish_current(&mut self) {
        if let Some(block) = self.current.take() {
            finish_current_block(block, &mut self.blocks, &mut self.quote_depth);
        }
    }

    fn start_wrap(&mut self, kind: WrapKind) {
        if let Some(collector) = inline_collector(&mut self.current) {
            collector.start(kind);
        }
    }

    fn end_wrap(&mut self, matches: impl Fn(&WrapKind) -> bool) {
        if let Some(collector) = inline_collector(&mut self.current) {
            collector.end(matches);
        }
    }

    fn start_item(&mut self) {
        self.finish_current();
        let marker = self.lists.last_mut().map(|list| {
            if list.ordered {
                let number = list.next_number;
                list.next_number = list.next_number.saturating_add(1);
                format!("{number}. ")
            } else {
                "• ".to_string()
            }
        });
        let indent = u8::try_from(self.lists.len().saturating_sub(1)).unwrap_or(0);
        self.current = Some(CurrentBlock::Item(ItemBuilder {
            marker,
            indent,
            inlines: InlineCollector::new(),
            checkbox: None,
        }));
    }

    fn start_tag(&mut self, tag: Tag<'a>) {
        match tag {
            Tag::Paragraph => {
                if self.current.is_none() {
                    self.current = Some(CurrentBlock::Paragraph(InlineCollector::new()));
                }
            }
            Tag::Heading { level, .. } => {
                self.finish_current();
                self.current = Some(CurrentBlock::Heading {
                    level: heading_level_number(level),
                    inlines: InlineCollector::new(),
                });
            }
            Tag::BlockQuote(_) => self.quote_depth += 1,
            Tag::CodeBlock(kind) => {
                self.finish_current();
                let language = match kind {
                    CodeBlockKind::Fenced(lang) => {
                        let trimmed = lang.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    }
                    CodeBlockKind::Indented => None,
                };
                self.code_block = Some((language, String::new()));
            }
            Tag::List(start) => {
                self.lists.push(match start {
                    Some(number) => ListState {
                        ordered: true,
                        next_number: number,
                    },
                    None => ListState {
                        ordered: false,
                        next_number: 1,
                    },
                });
            }
            Tag::Item => self.start_item(),
            Tag::Strong => self.start_wrap(WrapKind::Strong),
            Tag::Emphasis => self.start_wrap(WrapKind::Emphasis),
            Tag::Strikethrough => self.start_wrap(WrapKind::Strikethrough),
            Tag::Link { dest_url, .. } => self.start_wrap(WrapKind::Link(dest_url.to_string())),
            _ => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                if !matches!(self.current, Some(CurrentBlock::Item(_))) {
                    self.finish_current();
                }
            }
            TagEnd::Heading(_) | TagEnd::Item => self.finish_current(),
            TagEnd::BlockQuote(_) => {
                self.finish_current();
                self.quote_depth = self.quote_depth.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                if let Some((language, text)) = self.code_block.take() {
                    self.blocks.push(Block::Code {
                        language,
                        text: text.trim_end_matches('\n').to_string(),
                    });
                }
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::Strong => self.end_wrap(|kind| matches!(kind, WrapKind::Strong)),
            TagEnd::Emphasis => self.end_wrap(|kind| matches!(kind, WrapKind::Emphasis)),
            TagEnd::Strikethrough => {
                self.end_wrap(|kind| matches!(kind, WrapKind::Strikethrough));
            }
            TagEnd::Link => self.end_wrap(|kind| matches!(kind, WrapKind::Link(_))),
            _ => {}
        }
    }

    fn handle_inline_event(&mut self, event: Event<'a>, range: Range<usize>) {
        match event {
            Event::Text(text) => {
                if let Some((_, buffer)) = self.code_block.as_mut() {
                    buffer.push_str(&text);
                } else if let Some(collector) = inline_collector(&mut self.current) {
                    collector.push_text(&text);
                }
            }
            Event::Code(code) => {
                if let Some(collector) = inline_collector(&mut self.current) {
                    collector.push_code(&code);
                }
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                if let Some(collector) = inline_collector(&mut self.current) {
                    collector.push_text(&math);
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                if self.code_block.is_none()
                    && let Some(collector) = inline_collector(&mut self.current)
                {
                    collector.push_text(&html);
                }
            }
            Event::FootnoteReference(reference) => {
                if let Some(collector) = inline_collector(&mut self.current) {
                    collector.push_text(&reference);
                }
            }
            Event::SoftBreak => {
                if self.code_block.is_none()
                    && let Some(collector) = inline_collector(&mut self.current)
                {
                    collector.push_text(" ");
                }
            }
            Event::HardBreak => {
                if self.code_block.is_none()
                    && let Some(collector) = inline_collector(&mut self.current)
                {
                    collector.push_text("\n");
                }
            }
            Event::Rule => {
                self.finish_current();
                self.blocks.push(Block::Rule);
            }
            Event::TaskListMarker(checked) => {
                if let Some(CurrentBlock::Item(item)) = self.current.as_mut()
                    && let Some(byte_range) = find_marker_range(self.source, range)
                {
                    item.checkbox = Some(ChecklistMarker {
                        byte_range,
                        checked,
                    });
                }
            }
            Event::Start(_) | Event::End(_) => {}
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.finish_current();
        self.blocks
    }
}

fn build_blocks<'a>(
    source: &'a str,
    parser: impl Iterator<Item = (Event<'a>, Range<usize>)>,
) -> Vec<Block> {
    let mut builder = BlockBuilder::new(source);
    for (event, range) in parser {
        match event {
            Event::Start(tag) => builder.start_tag(tag),
            Event::End(tag) => builder.end_tag(tag),
            other => builder.handle_inline_event(other, range),
        }
    }
    builder.finish()
}

fn heading_level_number(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn find_marker_range(source: &str, range: Range<usize>) -> Option<Range<usize>> {
    let slice = source.get(range.clone())?;
    if let Some(offset) = ["[ ]", "[x]", "[X]"]
        .into_iter()
        .filter_map(|pattern| slice.find(pattern))
        .min()
    {
        let start = range.start + offset;
        return Some(start..start + 3);
    }
    if slice.len() == 3 && matches!(slice.as_bytes(), b"[ ]" | b"[x]" | b"[X]") {
        return Some(range);
    }
    // Fall back to locating the task marker on the same source line when the
    // event range only covers part of a list item span.
    let tail = source.get(range.start..)?;
    let line_len = tail.find('\n').unwrap_or(tail.len());
    let line = &tail[..line_len];
    if let Some(offset) = ["[ ]", "[x]", "[X]"]
        .into_iter()
        .filter_map(|pattern| line.find(pattern))
        .min()
    {
        let start = range.start + offset;
        return Some(start..start + 3);
    }
    None
}

fn inline_collector(current: &mut Option<CurrentBlock>) -> Option<&mut InlineCollector> {
    if current.is_none() {
        *current = Some(CurrentBlock::Paragraph(InlineCollector::new()));
    }
    match current {
        Some(CurrentBlock::Paragraph(collector)) => Some(collector),
        Some(CurrentBlock::Heading { inlines, .. }) => Some(inlines),
        Some(CurrentBlock::Item(item)) => Some(&mut item.inlines),
        None => None,
    }
}

fn finish_current_block(block: CurrentBlock, blocks: &mut Vec<Block>, quote_depth: &mut usize) {
    match block {
        CurrentBlock::Paragraph(collector) => {
            let inlines = collector.finish();
            if inlines.is_empty() {
                return;
            }
            if *quote_depth > 0 {
                blocks.push(Block::Quote(inlines));
            } else {
                blocks.push(Block::Paragraph(inlines));
            }
        }
        CurrentBlock::Heading { level, inlines } => {
            let inlines = inlines.finish();
            if !inlines.is_empty() {
                blocks.push(Block::Heading { level, inlines });
            }
        }
        CurrentBlock::Item(item) => {
            let inlines = item.inlines.finish();
            blocks.push(Block::ListItem {
                marker: item.marker,
                indent: item.indent,
                inlines,
                checkbox: item.checkbox,
            });
        }
    }
}

fn plain_text_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Strong(items)
            | Inline::Emphasis(items)
            | Inline::Strikethrough(items)
            | Inline::Link { inlines: items, .. } => out.push_str(&plain_text_inlines(items)),
        }
    }
    out
}

fn plain_text_lines(blocks: &[Block]) -> Vec<String> {
    let mut lines = Vec::new();
    for block in blocks {
        match block {
            Block::Heading { inlines, .. }
            | Block::Paragraph(inlines)
            | Block::Quote(inlines)
            | Block::ListItem { inlines, .. } => {
                let text = plain_text_inlines(inlines);
                for line in text.split('\n') {
                    lines.push(line.to_string());
                }
            }
            Block::Code { text, .. } => {
                for line in text.split('\n') {
                    lines.push(line.to_string());
                }
            }
            Block::Rule => {}
        }
    }
    lines
}

const BODY_TEXT_SIZE: f32 = 12.5;

#[derive(Clone, Copy)]
struct InlineStyle {
    size: f32,
    line_height: f32,
    weight: FontWeight,
    color: gpui::Hsla,
}

impl InlineStyle {
    fn new(size: f32, weight: FontWeight, color: gpui::Hsla) -> Self {
        Self {
            size,
            line_height: size * 1.45,
            weight,
            color,
        }
    }

    fn with_weight(self, weight: FontWeight) -> Self {
        Self { weight, ..self }
    }

    fn with_color(self, color: gpui::Hsla) -> Self {
        Self { color, ..self }
    }
}

fn body_text_style(theme: Theme) -> InlineStyle {
    InlineStyle::new(BODY_TEXT_SIZE, FontWeight::NORMAL, theme.text_secondary)
}

fn render_inlines(
    inlines: &[Inline],
    style: InlineStyle,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let mut container = div().flex().flex_wrap().items_center().gap_0p5();
    for inline in inlines {
        container = container.child(render_inline(inline, style, theme, cx));
    }
    container
}

fn render_inline(
    inline: &Inline,
    style: InlineStyle,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    match inline {
        Inline::Text(text) => {
            let display = text.replace('\n', " ");
            div()
                .text_size(theme.font_px(style.size))
                .line_height(theme.font_px(style.line_height))
                .font_weight(style.weight)
                .text_color(style.color)
                .child(display)
        }
        Inline::Strong(items) => {
            render_inlines(items, style.with_weight(FontWeight::SEMIBOLD), theme, cx)
        }
        Inline::Emphasis(items) => render_inlines(items, style, theme, cx).italic(),
        Inline::Strikethrough(items) => {
            render_inlines(items, style.with_color(theme.text_muted), theme, cx).line_through()
        }
        Inline::Code(code) => div()
            .px(px(4.0))
            .rounded(px(3.0))
            .bg(theme.surface_hover)
            .font_family("Menlo")
            .text_size(theme.font_px((style.size - 1.5).max(11.0)))
            .text_color(theme.accent_text)
            .child(code.clone()),
        Inline::Link { inlines, url } => {
            let url_for_click = url.clone();
            div()
                .underline()
                .cursor_pointer()
                .hover(move |s| s.text_color(theme.accent))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event, _window, cx| {
                        cx.stop_propagation();
                        open_validated_url(this, &url_for_click, cx);
                    }),
                )
                .child(render_inlines(
                    inlines,
                    style.with_color(theme.accent_text),
                    theme,
                    cx,
                ))
        }
    }
}

/// Opens an already-validated external URL or reports a validation error.
pub(crate) fn open_validated_url(
    view: &mut WorkspaceView,
    raw: &str,
    cx: &mut Context<'_, WorkspaceView>,
) {
    match validate_external_url(raw) {
        Ok(url) => cx.open_url(&url),
        Err(err) => {
            view.status_message = Some(err.to_string());
            cx.notify();
        }
    }
}

/// Renders Markdown into native GPUI elements; checklist markers are clickable when
/// a `task_id` is provided.
pub(crate) fn render_markdown(
    view: &mut WorkspaceView,
    task_id: Option<TaskId>,
    source: &str,
    entity_key: MarkdownEntityKey,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    let doc = view.markdown_cache.get_or_parse(entity_key, source);
    let blocks = Rc::clone(&doc);
    let mut container = div().flex().flex_col().gap_1p5().w_full();
    for block in &blocks.blocks {
        container = container.child(render_block(block, task_id, theme, cx));
    }
    container
}

#[allow(clippy::too_many_lines)]
fn render_block(
    block: &Block,
    task_id: Option<TaskId>,
    theme: Theme,
    cx: &mut Context<'_, WorkspaceView>,
) -> Div {
    match block {
        Block::Heading { level, inlines } => {
            let (size, weight, spacious) = match level {
                1 => (15.5, FontWeight::BOLD, true),
                2 => (14.0, FontWeight::SEMIBOLD, true),
                3 => (13.0, FontWeight::SEMIBOLD, false),
                _ => (BODY_TEXT_SIZE, FontWeight::SEMIBOLD, false),
            };
            let heading = render_inlines(
                inlines,
                InlineStyle::new(size, weight, theme.text_primary),
                theme,
                cx,
            );
            if spacious {
                heading.mt_1p5().mb_0p5()
            } else {
                heading.mt_1().mb_0p5()
            }
        }
        Block::Paragraph(inlines) => render_inlines(inlines, body_text_style(theme), theme, cx),
        Block::Quote(inlines) => div()
            .pl_2()
            .border_l_2()
            .border_color(theme.accent)
            .child(render_inlines(inlines, body_text_style(theme), theme, cx)),
        Block::Rule => div().w_full().h(px(1.0)).bg(theme.grid_line),
        Block::Code { text, .. } => div()
            .w_full()
            .p_2()
            .rounded(px(5.0))
            .bg(theme.surface_hover)
            .font_family("Menlo")
            .text_size(theme.font_px(11.0))
            .text_color(theme.text_primary)
            .child(text.clone()),
        Block::ListItem {
            marker,
            indent,
            inlines,
            checkbox,
        } => {
            let mut row = div()
                .w_full()
                .flex()
                .items_start()
                .gap_1p5()
                .pl(px(f32::from(*indent) * 12.0));
            if let Some(marker) = checkbox {
                let range = marker.byte_range.clone();
                let checked = marker.checked;
                let checkbox_el = div()
                    .size(px(20.0))
                    .flex_shrink_0()
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(task_id.is_some(), |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(theme.surface_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event, _window, cx| {
                                    cx.stop_propagation();
                                    if let Some(task_id) = task_id {
                                        this.queue_toggle_checklist(
                                            task_id,
                                            range.clone(),
                                            !checked,
                                            cx,
                                        );
                                    }
                                }),
                            )
                    })
                    .child(
                        div()
                            .size(px(13.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(if checked {
                                theme.accent
                            } else {
                                theme.text_muted
                            })
                            .bg(if checked {
                                theme.accent
                            } else {
                                gpui::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(theme.font_px(10.0))
                            .line_height(px(10.0))
                            .text_color(theme.on_accent)
                            .when(checked, |el| el.child("✓")),
                    );
                row = row.child(checkbox_el);
            } else if let Some(marker) = marker {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(theme.font_px(BODY_TEXT_SIZE))
                        .text_color(theme.text_muted)
                        .child(marker.clone()),
                );
            }
            row.child(render_inlines(inlines, body_text_style(theme), theme, cx))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use flux_core::TaskId;

    use super::{
        Block, Inline, MarkdownCache, MarkdownEntityKey, find_marker_range, parse_markdown,
    };

    #[test]
    fn parses_headings_inline_styles_and_checklists() {
        let source = "# Heading\n\n**bold** and `code` [site](https://example.com)\n\n- [ ] one\n- [X] two\n\n`[ ]` inline code is not a task\n";
        let doc = parse_markdown(source);
        assert_eq!(doc.first_line, "Heading");
        assert!(matches!(
            doc.blocks.first(),
            Some(Block::Heading { level: 1, .. })
        ));
        let Some(Block::Paragraph(inlines)) = doc.blocks.get(1) else {
            panic!("paragraph block expected");
        };
        assert!(matches!(inlines.first(), Some(Inline::Strong(_))));
        assert!(
            inlines
                .iter()
                .any(|inline| matches!(inline, Inline::Code(code) if code == "code"))
        );
        assert!(inlines.iter().any(|inline| matches!(
            inline,
            Inline::Link { url, .. } if url == "https://example.com"
        )));
        assert!(doc.preview.contains("bold"));

        let markers: Vec<(std::ops::Range<usize>, bool)> = doc
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::ListItem {
                    checkbox: Some(marker),
                    ..
                } => Some((marker.byte_range.clone(), marker.checked)),
                _ => None,
            })
            .collect();
        assert_eq!(markers.len(), 2);
        assert_eq!(&source[markers[0].0.clone()], "[ ]");
        assert!(!markers[0].1);
        assert_eq!(&source[markers[1].0.clone()], "[X]");
        assert!(markers[1].1);
    }

    #[test]
    fn atx_headings_require_whitespace_after_hashes() {
        let doc = parse_markdown("# 标题\n\n####手动\n");
        assert!(matches!(
            doc.blocks.first(),
            Some(Block::Heading { level: 1, .. })
        ));
        assert!(matches!(doc.blocks.get(1), Some(Block::Paragraph(_))));
    }

    #[test]
    fn parses_code_blocks_quotes_and_rules() {
        let doc = parse_markdown("> quoted\n\n```rust\nfn main() {}\n```\n\n---\n");
        assert!(matches!(doc.blocks.first(), Some(Block::Quote(_))));
        assert!(doc.blocks.iter().any(|block| matches!(
            block,
            Block::Code { language: Some(lang), text } if lang == "rust" && text.contains("fn main")
        )));
        assert!(matches!(doc.blocks.last(), Some(Block::Rule)));
    }

    #[test]
    fn marker_lookup_stays_on_the_event_line() {
        let source = "- [ ] a\n- [x] b\n";
        let second_line_start = source.find("- [x]").unwrap_or(0);
        let found = find_marker_range(source, second_line_start..second_line_start + 2);
        assert_eq!(found, Some(second_line_start + 2..second_line_start + 5));
        let none = find_marker_range("plain text", 0..3);
        assert_eq!(none, None);
    }

    #[test]
    fn cache_hits_by_entity_and_content_hash_and_is_bounded() {
        let cache = MarkdownCache::default();
        let key = MarkdownEntityKey::Task(TaskId(1));
        let first = cache.get_or_parse(key, "- [ ] a");
        let second = cache.get_or_parse(key, "- [ ] a");
        assert!(Rc::ptr_eq(&first, &second));
        let changed = cache.get_or_parse(key, "- [x] a");
        assert!(!Rc::ptr_eq(&first, &changed));
        assert_eq!(
            cache
                .get_or_parse(MarkdownEntityKey::Task(TaskId(2)), "## Title\n\n- item")
                .first_line,
            "Title"
        );
        for index in 0..i64::try_from(super::MARKDOWN_CACHE_CAPACITY + 16).unwrap_or(528) {
            let _ = cache.get_or_parse(
                MarkdownEntityKey::Task(TaskId(index)),
                &format!("item {index}"),
            );
        }
        assert!(cache.entries.borrow().len() <= super::MARKDOWN_CACHE_CAPACITY);
    }
}
