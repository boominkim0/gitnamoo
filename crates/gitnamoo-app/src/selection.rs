//! Mouse text selection + copy for read-only text (gpui has no selectable text).
//!
//! A view owns one [`Selection`]. Independent text blocks use [`Doc::Info`];
//! a diff is one multi-line document ([`Doc::Diff`]) whose lines are the rows
//! of a uniform list, so selection can span rows that are scrolled away.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gitnamoo_core::cli::FileDiff;
use gpui::{
    AnyElement, Context, CursorStyle, HighlightStyle, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, StyledText, TextLayout,
    UniformListScrollHandle, div, point,
};

use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Doc {
    Info(u32),
    /// Rows of a single-column code list (diff or whole file).
    Diff,
    /// Left / right column of the side-by-side comparison.
    SplitLeft,
    SplitRight,
}

/// (line, byte index) anchor and head inside one document.
#[derive(Clone, Copy, Debug)]
pub struct TextSel {
    pub doc: Doc,
    pub anchor: (u32, usize),
    pub head: (u32, usize),
}

impl TextSel {
    pub fn ordered(&self) -> ((u32, usize), (u32, usize)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    /// Selected byte range within `line` of `doc`, if any.
    pub fn range_in(&self, doc: Doc, line: u32, len: usize) -> Option<std::ops::Range<usize>> {
        if self.doc != doc {
            return None;
        }
        let (a, b) = self.ordered();
        if line < a.0 || line > b.0 {
            return None;
        }
        let from = if line == a.0 { a.1.min(len) } else { 0 };
        let to = if line == b.0 { b.1.min(len) } else { len };
        (from < to).then_some(from..to)
    }
}

/// Views that own a [`Selection`] so text elements can route mouse-downs to it.
pub trait SelectHost: 'static + Sized {
    fn selection(&mut self) -> &mut Selection;
}

pub struct Selection {
    sel: Option<TextSel>,
    /// Text laid out this frame, keyed by (document, line), for hit-testing and copying.
    layouts: Rc<RefCell<HashMap<(Doc, u32), (TextLayout, SharedString)>>>,
    dragging: bool,
    /// Line texts of row documents (needed for rows scrolled out of view).
    docs: HashMap<Doc, Arc<[Box<str>]>>,
    diff_scroll: UniformListScrollHandle,
    row_h: f32,
}

impl Selection {
    pub fn new(diff_scroll: UniformListScrollHandle, row_h: f32) -> Self {
        Self {
            sel: None,
            layouts: Rc::default(),
            dragging: false,
            docs: HashMap::new(),
            diff_scroll,
            row_h,
        }
    }

    /// Call at the start of every render; selectable text re-registers itself.
    pub fn begin_frame(&self) {
        self.layouts.borrow_mut().clear();
    }

    /// The diff whose rows form [`Doc::Diff`]. Clears any selection.
    pub fn set_diff(&mut self, diff: Arc<FileDiff>) {
        let lines: Arc<[Box<str>]> = diff.lines.iter().map(|l| l.text.clone()).collect();
        self.docs.clear();
        self.docs.insert(Doc::Diff, lines);
        self.sel = None;
    }

    /// Replace all row documents (e.g. both columns of a comparison).
    pub fn set_docs(&mut self, docs: impl IntoIterator<Item = (Doc, Arc<[Box<str>]>)>) {
        self.docs = docs.into_iter().collect();
        self.sel = None;
    }

    /// Select a whole row document (⌘A). Uses the document last clicked if any.
    pub fn select_all(&mut self, fallback: Doc) {
        let doc = self.sel.map(|s| s.doc).filter(|d| self.docs.contains_key(d)).unwrap_or(fallback);
        if let Some(lines) = self.docs.get(&doc)
            && !lines.is_empty()
        {
            let last = lines.len() - 1;
            self.sel = Some(TextSel { doc, anchor: (0, 0), head: (last as u32, lines[last].len()) });
        }
    }

    /// Returns true if something was deselected.
    pub fn clear(&mut self) -> bool {
        self.sel.take().is_some()
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    /// Text wrapped so it can be selected with the mouse.
    pub fn text<V: SelectHost>(&self, doc: Doc, line: u32, text: impl Into<SharedString>, cx: &mut Context<V>) -> AnyElement {
        let text = text.into();
        let highlight = self.sel.and_then(|s| s.range_in(doc, line, text.len())).map(|r| {
            (r, HighlightStyle { background_color: Some(theme::text_selection().into()), ..Default::default() })
        });
        let styled = StyledText::new(text.clone()).with_highlights(highlight);
        self.layouts.borrow_mut().insert((doc, line), (styled.layout().clone(), text));
        div()
            .cursor(CursorStyle::IBeam)
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut V, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.selection().mouse_down(doc, line, ev);
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn mouse_down(&mut self, doc: Doc, line: u32, ev: &MouseDownEvent) {
        let at = self.hit_test(doc, ev.position).unwrap_or((line, 0));
        if ev.click_count >= 2 {
            // Double-click selects the whole line/block.
            let len = self.layouts.borrow().get(&(doc, line)).map_or(0, |(_, t)| t.len());
            self.sel = Some(TextSel { doc, anchor: (line, 0), head: (line, len) });
        } else if let Some(sel) = self.sel.filter(|s| ev.modifiers.shift && s.doc == doc) {
            self.sel = Some(TextSel { head: at, ..sel });
        } else {
            self.sel = Some(TextSel { doc, anchor: at, head: at });
        }
        self.dragging = true;
    }

    /// Extend the selection to the pointer while dragging. Returns true if it changed.
    pub fn drag_to(&mut self, pos: Point<Pixels>) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(sel) = self.sel else { return false };
        match self.hit_test(sel.doc, pos) {
            Some(head) => {
                self.sel = Some(TextSel { head, ..sel });
                true
            }
            None => false,
        }
    }

    /// (line, byte index) under `pos` for a document.
    fn hit_test(&self, doc: Doc, pos: Point<Pixels>) -> Option<(u32, usize)> {
        let layouts = self.layouts.borrow();
        let index = |layout: &TextLayout, pos| match layout.index_for_position(pos) {
            Ok(i) | Err(i) => i,
        };
        match doc {
            Doc::Info(_) => layouts.get(&(doc, 0)).map(|(l, _)| (0, index(l, pos))),
            _ => {
                let lines = self.docs.get(&doc)?;
                let len = lines.len();
                if len == 0 {
                    return None;
                }
                // Row under the pointer from the list's scroll state (rows are uniform).
                let state = self.diff_scroll.0.borrow();
                let b = state.base_handle.bounds();
                let rel = f32::from(pos.y - b.origin.y) - f32::from(state.base_handle.offset().y);
                let row = ((rel / self.row_h).floor().max(0.0) as usize).min(len - 1) as u32;
                drop(state);
                match layouts.get(&(doc, row)) {
                    Some((l, _)) => {
                        let lb = l.bounds();
                        Some((row, index(l, point(pos.x, lb.origin.y + lb.size.height / 2.0))))
                    }
                    // Row not rendered (scrolled away): select to its start or end.
                    None => {
                        let below = self.sel.is_some_and(|s| row >= s.anchor.0);
                        Some((row, if below { lines[row as usize].len() } else { 0 }))
                    }
                }
            }
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let sel = self.sel?;
        let (a, b) = sel.ordered();
        match sel.doc {
            Doc::Info(_) => {
                let layouts = self.layouts.borrow();
                let (_, text) = layouts.get(&(sel.doc, 0))?;
                text.get(a.1.min(text.len())..b.1.min(text.len())).map(str::to_string)
            }
            doc => {
                let lines = self.docs.get(&doc)?;
                let mut out = String::new();
                for line in a.0..=b.0 {
                    let Some(l) = lines.get(line as usize) else { break };
                    if let Some(r) = sel.range_in(doc, line, l.len()) {
                        out.push_str(l.get(r).unwrap_or(""));
                    }
                    if line < b.0 {
                        out.push('\n');
                    }
                }
                Some(out)
            }
        }
        .filter(|t| !t.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::{Doc, TextSel};

    #[test]
    fn selection_ranges() {
        // Drag upwards from line 3 col 2 to line 1 col 4.
        let s = TextSel { doc: Doc::Diff, anchor: (3, 2), head: (1, 4) };
        assert_eq!(s.range_in(Doc::Diff, 0, 10), None);
        assert_eq!(s.range_in(Doc::Diff, 1, 10), Some(4..10));
        assert_eq!(s.range_in(Doc::Diff, 2, 7), Some(0..7));
        assert_eq!(s.range_in(Doc::Diff, 3, 10), Some(0..2));
        assert_eq!(s.range_in(Doc::Info(1), 1, 10), None);
        let one = TextSel { doc: Doc::Info(2), anchor: (0, 5), head: (0, 1) };
        assert_eq!(one.range_in(Doc::Info(2), 0, 3), Some(1..3));
    }
}
