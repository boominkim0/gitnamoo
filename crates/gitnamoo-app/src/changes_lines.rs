//! Hunk and line actions in the 작업사항 diff: "덩어리 준비/취소/버리기" on each
//! hunk header, and lines picked in the gutter for "고른 줄 준비/취소".

use std::collections::BTreeSet;

use gitnamoo_core::cli::{DiffLine, LineKind};
use gitnamoo_core::stage_parts::{self, ApplyTo, RowTarget};
use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, PromptLevel, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::*, px,
};

use super::ChangesView;
use crate::theme;

/// Width of the two line-number columns and the sign column of a diff row.
const GUTTER_W: f32 = 44.0 + 44.0 + 14.0;

impl ChangesView {
    fn picked_staged(&self) -> Option<bool> {
        self.pick.as_ref().map(|p| p.staged)
    }

    /// Wrap a diff row with its hunk buttons or a clickable gutter for picking lines.
    pub(super) fn with_line_actions(&self, ix: usize, line: &DiffLine, row: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        if self.patch.is_none() {
            return row;
        }
        let Some(staged) = self.picked_staged() else { return row };
        let busy = self.busy;
        match self.targets.get(ix).copied() {
            Some(RowTarget::Hunk(h)) => {
                let buttons = div()
                    .absolute()
                    .top_0()
                    .right(px(10.))
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(mini_button(
                        SharedString::from(format!("hunk-apply-{h}")),
                        if staged { "덩어리 취소" } else { "덩어리 준비" },
                        false,
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            let to = if staged { ApplyTo::Unstage } else { ApplyTo::Stage };
                            this.apply_hunk(h, to, window, cx);
                        }),
                    ))
                    .when(!staged, |d| {
                        d.child(mini_button(
                            SharedString::from(format!("hunk-discard-{h}")),
                            "덩어리 버리기",
                            true,
                            busy,
                            cx.listener(move |this, _, window, cx| this.confirm_discard_hunk(h, window, cx)),
                        ))
                    });
                div().relative().w_full().child(row).child(buttons).into_any_element()
            }
            Some(RowTarget::Line(..)) if matches!(line.kind, LineKind::Added | LineKind::Removed) => {
                let picked = self.picked_rows.contains(&ix);
                // A picked line gets a tint over the whole row and a strong
                // gutter, so it stands out from the added/removed colors.
                let dark = theme::is_dark();
                let mut row_tint = theme::accent();
                row_tint.a = if dark { 0.24 } else { 0.16 };
                let mut gutter_tint = theme::accent();
                gutter_tint.a = if dark { 0.6 } else { 0.45 };
                let highlight = picked.then(|| div().absolute().top_0().left_0().size_full().bg(row_tint));
                let gutter = div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(px(GUTTER_W))
                    .cursor_pointer()
                    .when(picked, |d| d.bg(gutter_tint).border_l_4().border_color(theme::accent()))
                    .when(!picked, |d| d.hover(|s| s.bg(theme::hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.click_line(ix, ev.modifiers.shift, cx);
                        }),
                    );
                div().relative().w_full().child(row).children(highlight).child(gutter).into_any_element()
            }
            _ => row,
        }
    }

    /// Toggle one changed line, or with Shift add every changed line from the anchor.
    fn click_line(&mut self, ix: usize, shift: bool, cx: &mut Context<Self>) {
        let changed = |i: usize| {
            self.diff.lines.get(i).is_some_and(|l| matches!(l.kind, LineKind::Added | LineKind::Removed))
                && matches!(self.targets.get(i), Some(RowTarget::Line(..)))
        };
        match self.row_anchor.filter(|_| shift) {
            Some(a) => {
                let range: Vec<usize> = (a.min(ix)..=a.max(ix)).filter(|&i| changed(i)).collect();
                self.picked_rows.extend(range);
            }
            None => {
                if !self.picked_rows.remove(&ix) {
                    self.picked_rows.insert(ix);
                }
                self.row_anchor = Some(ix);
            }
        }
        cx.notify();
    }

    /// "고른 줄 준비 (n)" / "고른 줄 취소 (n)" and "선택 해제" for the diff header.
    pub(super) fn picked_lines_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.picked_rows.is_empty() || self.patch.is_none() {
            return None;
        }
        let staged = self.picked_staged()?;
        let n = self.picked_rows.len();
        let label: SharedString = format!("{} ({n})", if staged { "고른 줄 취소" } else { "고른 줄 준비" }).into();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(super::small_button(
                    "picked-lines-clear".into(),
                    "선택 해제",
                    self.busy,
                    cx.listener(|this, _, _, cx| {
                        this.picked_rows.clear();
                        this.row_anchor = None;
                        cx.notify();
                    }),
                ))
                .child(super::accent_button(
                    "picked-lines-apply".into(),
                    label,
                    self.busy,
                    cx.listener(move |this, _, window, cx| this.apply_picked_lines(staged, window, cx)),
                ))
                .into_any_element(),
        )
    }

    fn apply_hunk(&mut self, h: usize, to: ApplyTo, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.patch.as_ref().and_then(|p| p.hunk_patch(h)) else { return };
        self.run(move |wd| stage_parts::apply(wd, &text, to), false, window, cx);
    }

    fn apply_picked_lines(&mut self, staged: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(patch) = self.patch.clone() else { return };
        let selected: BTreeSet<(usize, usize)> = self
            .picked_rows
            .iter()
            .filter_map(|&i| match self.targets.get(i) {
                Some(RowTarget::Line(h, l)) => Some((*h, *l)),
                _ => None,
            })
            .collect();
        let Some(text) = patch.lines_patch(&selected, staged) else { return };
        let to = if staged { ApplyTo::Unstage } else { ApplyTo::Stage };
        self.run(move |wd| stage_parts::apply(wd, &text, to), false, window, cx);
    }

    fn confirm_discard_hunk(&mut self, h: usize, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "이 덩어리의 변경을 버릴까요?",
            Some("작업 폴더에서 이 부분이 마지막으로 준비하거나 커밋한 내용으로 돌아갑니다. 되돌릴 수 없습니다."),
            &["버리기", "취소"],
            cx,
        );
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            window_handle
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| this.apply_hunk(h, ApplyTo::Discard, window, cx)).ok();
                })
                .ok();
        })
        .detach();
    }
}

/// A compact button that fits inside an 18px diff row.
pub(super) fn mini_button(
    id: SharedString,
    label: &'static str,
    danger: bool,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(15.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if danger { theme::danger() } else { theme::text_soft() })
        .bg(theme::bg())
        .border_1()
        .border_color(theme::border())
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(on_click)
        })
        .child(label)
}
