//! Text input with IME support (Korean composition etc.), single- or multi-line.
//!
//! Adapted from gpui's `examples/input.rs` (Apache-2.0, Zed Industries) and
//! extended with multiple lines: Enter inserts a newline, ↑/↓ move between
//! lines, and the element grows with its content up to `max_lines`.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::*;

use crate::theme;

actions!(
    text_input,
    [
        Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectUp, SelectDown,
        SelectAll, Home, End, Enter, ShowCharacterPalette, Paste, Cut, Copy
    ]
);

pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    let c = Some("TextInput");
    vec![
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new(sec!("a"), SelectAll, c),
        KeyBinding::new(sec!("v"), Paste, c),
        KeyBinding::new(sec!("c"), Copy, c),
        KeyBinding::new(sec!("x"), Cut, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("enter", Enter, c),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, c),
    ]
}

/// Emitted by a single-line input when Enter is pressed.
pub struct EnterPressed;

const LINE_H: f32 = 20.0;

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    multiline: bool,
    max_lines: usize,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// Shaped visible lines from the last paint, with their byte start offsets.
    last_lines: Vec<(usize, ShapedLine)>,
    last_bounds: Option<Bounds<Pixels>>,
    /// First visible line (multi-line inputs scroll to keep the cursor visible).
    scroll_top: usize,
    is_selecting: bool,
}

impl EventEmitter<EnterPressed> for TextInput {}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into(),
            multiline: false,
            max_lines: 1,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_bounds: None,
            scroll_top: 0,
            is_selecting: false,
        }
    }

    /// Make this a multi-line input that grows up to `max_lines` before scrolling.
    pub fn multiline(mut self, max_lines: usize) -> Self {
        self.multiline = true;
        self.max_lines = max_lines.max(1);
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Start with `text` already typed (cursor at the end).
    pub fn with_text(mut self, text: &str) -> Self {
        self.content = text.to_string().into();
        self.selected_range = text.len()..text.len();
        self
    }

    /// Replace the whole text (cursor at the end).
    pub fn set_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.reset(window, cx);
        self.content = text.to_string().into();
        self.selected_range = text.len()..text.len();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_lines.clear();
        self.last_bounds = None;
        self.scroll_top = 0;
        self.is_selecting = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    // ------------------------------------------------------------ line maths

    /// Byte ranges of each logical line (without the `\n`).
    fn line_ranges(&self) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let mut start = 0;
        for (i, ch) in self.content.char_indices() {
            if ch == '\n' {
                out.push(start..i);
                start = i + 1;
            }
        }
        out.push(start..self.content.len());
        out
    }

    fn line_of(&self, offset: usize) -> usize {
        self.content[..offset.min(self.content.len())].matches('\n').count()
    }

    fn visible_lines(&self) -> usize {
        self.line_ranges().len().clamp(1, self.max_lines)
    }

    /// Keep the cursor's line inside the visible window.
    fn scroll_to_cursor(&mut self) {
        let line = self.line_of(self.cursor_offset());
        let visible = self.visible_lines();
        if line < self.scroll_top {
            self.scroll_top = line;
        } else if line >= self.scroll_top + visible {
            self.scroll_top = line + 1 - visible;
        }
        let total = self.line_ranges().len();
        self.scroll_top = self.scroll_top.min(total.saturating_sub(visible));
    }

    /// Offset on the line `delta` away from the cursor, keeping the x position.
    fn vertical_offset(&self, delta: isize) -> Option<usize> {
        let lines = self.line_ranges();
        let cur = self.cursor_offset();
        let line = self.line_of(cur);
        let target = line as isize + delta;
        if target < 0 || target as usize >= lines.len() {
            return None;
        }
        let target = target as usize;
        let x = self.x_for_offset(cur).unwrap_or(px(0.));
        let r = &lines[target];
        let shaped = self.last_lines.iter().find(|(s, _)| *s == r.start).map(|(_, l)| l);
        Some(match shaped {
            Some(l) => r.start + l.closest_index_for_x(x).min(r.len()),
            None => r.start + (cur - lines[line].start).min(r.len()),
        })
    }

    fn x_for_offset(&self, offset: usize) -> Option<Pixels> {
        let lines = self.line_ranges();
        let r = &lines[self.line_of(offset)];
        let (_, l) = self.last_lines.iter().find(|(s, _)| *s == r.start)?;
        Some(l.x_for_index(offset - r.start))
    }

    // --------------------------------------------------------------- actions

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical_offset(-1).unwrap_or(0);
        self.move_to(to, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical_offset(1).unwrap_or(self.content.len());
        self.move_to(to, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical_offset(-1).unwrap_or(0);
        self.select_to(to, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical_offset(1).unwrap_or(self.content.len());
        self.select_to(to, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    /// Start of the current line.
    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let r = &self.line_ranges()[self.line_of(self.cursor_offset())];
        self.move_to(r.start, window, cx);
    }

    /// End of the current line.
    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let r = &self.line_ranges()[self.line_of(self.cursor_offset())];
        self.move_to(r.end, window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.replace_text_in_range(None, "\n", window, cx);
        } else {
            cx.emit(EnterPressed);
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        window.focus(&self.focus_handle, cx);
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn show_character_palette(&mut self, _: &ShowCharacterPalette, window: &mut Window, _: &mut Context<Self>) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = if self.multiline { text } else { text.replace('\n', " ") };
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.scroll_to_cursor();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else { return 0 };
        if position.y < bounds.top() && self.scroll_top == 0 {
            return 0;
        }
        let row = (f32::from(position.y - bounds.top()) / LINE_H).floor().max(0.0) as usize;
        let lines = self.line_ranges();
        let line = (self.scroll_top + row).min(lines.len() - 1);
        let r = &lines[line];
        match self.last_lines.iter().find(|(s, _)| *s == r.start) {
            Some((_, l)) => r.start + l.closest_index_for_x(position.x - bounds.left()).min(r.len()),
            None => r.end,
        }
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.scroll_to_cursor();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(idx, _)| (idx < offset).then_some(idx)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    /// Window-space bounds of a byte range on one line (for IME candidate windows).
    fn range_bounds(&self, range: Range<usize>, bounds: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let line = self.line_of(range.start);
        let lines = self.line_ranges();
        let r = &lines[line];
        let (_, l) = self.last_lines.iter().find(|(s, _)| *s == r.start)?;
        let top = bounds.top() + px(LINE_H * line.saturating_sub(self.scroll_top) as f32);
        let end = range.end.min(r.end);
        Some(Bounds::from_corners(
            point(bounds.left() + l.x_for_index(range.start - r.start), top),
            point(bounds.left() + l.x_for_index(end - r.start), top + px(LINE_H)),
        ))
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
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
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
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = if self.multiline { new_text.to_string() } else { new_text.replace('\n', " ") };
        self.content = (self.content[0..range.start].to_owned() + &new_text + &self.content[range.end..]).into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        self.scroll_to_cursor();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.content = (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        self.marked_range = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.scroll_to_cursor();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        self.range_bounds(range, bounds)
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx).into_iter().collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?;
        Some(self.offset_to_utf16(self.index_for_mouse_position(point)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    lines: Vec<(usize, ShapedLine)>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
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
        let lines = self.input.read(cx).visible_lines();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(LINE_H * lines as f32).into();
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
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let selected = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let empty = input.content.is_empty();

        let ranges = if empty { vec![0..input.placeholder.len()] } else { input.line_ranges() };
        let first = input.scroll_top.min(ranges.len().saturating_sub(1));
        let visible = input.visible_lines();
        let mut lines = Vec::new();
        let mut selections = Vec::new();
        let mut cursor_quad = None;

        for (row, r) in ranges.iter().enumerate().skip(first).take(visible) {
            let top = bounds.top() + px(LINE_H * (row - first) as f32);
            let (text, color): (SharedString, _) = if empty {
                (input.placeholder.clone(), theme::text_dim().into())
            } else {
                (input.content[r.clone()].to_string().into(), style.color)
            };
            let base = TextRun {
                len: text.len(),
                font: style.font(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            // Underline the part of an IME composition that falls on this line.
            let runs = match input.marked_range.as_ref().filter(|_| !empty) {
                Some(m) if m.start < r.end && m.end > r.start => {
                    let s = m.start.max(r.start) - r.start;
                    let e = m.end.min(r.end) - r.start;
                    let underline = UnderlineStyle { color: Some(color), thickness: px(1.0), wavy: false };
                    [
                        TextRun { len: s, ..base.clone() },
                        TextRun { len: e - s, underline: Some(underline), ..base.clone() },
                        TextRun { len: text.len() - e, ..base },
                    ]
                    .into_iter()
                    .filter(|r| r.len > 0)
                    .collect()
                }
                _ => vec![base],
            };
            let line = window.text_system().shape_line(text, font_size, &runs, None);

            if !empty {
                let s = selected.start.max(r.start);
                let e = selected.end.min(r.end);
                if s < e || (selected.start <= r.start && selected.end > r.end) {
                    let x0 = line.x_for_index(s.saturating_sub(r.start).min(r.len()));
                    let mut x1 = line.x_for_index(e.saturating_sub(r.start).min(r.len()));
                    if selected.end > r.end {
                        x1 += px(6.); // show that the newline is selected
                    }
                    selections.push(fill(
                        Bounds::from_corners(point(bounds.left() + x0, top), point(bounds.left() + x1, top + px(LINE_H))),
                        theme::text_selection(),
                    ));
                }
            }
            let cursor_here = if empty { row == 0 } else { cursor >= r.start && cursor <= r.end };
            if selected.is_empty() && cursor_here {
                let x = if empty { px(0.) } else { line.x_for_index(cursor - r.start) };
                cursor_quad =
                    Some(fill(Bounds::new(point(bounds.left() + x, top + px(2.)), size(px(1.5), px(LINE_H - 4.))), theme::accent()));
            }
            lines.push((if empty { 0 } else { r.start }, line));
        }
        PrepaintState { lines, cursor: cursor_quad, selections }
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
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        for q in prepaint.selections.drain(..) {
            window.paint_quad(q)
        }
        for (row, (_, line)) in prepaint.lines.iter().enumerate() {
            let origin = point(bounds.left(), bounds.top() + px(LINE_H * row as f32));
            line.paint(origin, px(LINE_H), gpui::TextAlign::Left, None, window, cx).ok();
        }
        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let lines = std::mem::take(&mut prepaint.lines);
        let empty = self.input.read(cx).content.is_empty();
        self.input.update(cx, |input, _cx| {
            input.last_lines = if empty { Vec::new() } else { lines };
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(_window);
        div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .px_2()
            .py(px(5.))
            .rounded_md()
            .border_1()
            .border_color(if focused { theme::accent() } else { theme::border() })
            .bg(theme::bg())
            .text_color(theme::text())
            .text_sm()
            .line_height(px(LINE_H))
            .overflow_hidden()
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
