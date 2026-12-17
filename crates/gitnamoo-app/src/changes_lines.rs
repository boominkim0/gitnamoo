//! Hunk and line actions in the 작업사항 diff: "구간 준비/취소/버리기" on each
//! hunk header, and lines picked in the gutter for "선택한 줄 준비/취소".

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
    /// `visible` is (left, width) of the part of the row on screen: the diff scrolls
    /// sideways, and the hunk buttons stay at the right edge of what is visible.
    pub(super) fn with_line_actions(
        &self,
        ix: usize,
        line: &DiffLine,
        row: AnyElement,
        visible: (f32, f32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.patch.is_none() {
            return row;
        }
        let Some(staged) = self.picked_staged() else { return row };
        let busy = self.busy;
        let target = self.targets.get(ix).copied();
        let row = self.with_hunk_hover(ix, row);
        match target {
            Some(RowTarget::Hunk(h)) => {
                let buttons = div()
                    .absolute()
                    .top_0()
                    .left(px(visible.0))
                    .w(px(visible.1))
                    .pr(px(10.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.))
                    .child(mini_button(
                        SharedString::from(format!("hunk-apply-{h}")),
                        if staged { "구간 취소" } else { "구간 준비" },
                        false,
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            let to = if staged { ApplyTo::Unstage } else { ApplyTo::Stage };
                            this.apply_hunk(h, to, window, cx);
                        }),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.set_hunk_hover(h, false, *hovered, cx)))
                    .tooltip(move |_, cx| {
                        crate::view::tooltip(
                            if staged {
                                "이 구간(강조된 부분)만 준비됨에서 빼서 준비 안 됨으로 돌립니다. 파일 내용은 그대로입니다."
                            } else {
                                "이 구간(강조된 부분)만 준비됨으로 올려 다음 커밋에 넣습니다. 파일의 다른 변경은 그대로 남습니다."
                            },
                            cx,
                        )
                    }))
                    .when(!staged, |d| {
                        d.child(mini_button(
                            SharedString::from(format!("hunk-discard-{h}")),
                            "구간 버리기",
                            true,
                            busy,
                            cx.listener(move |this, _, window, cx| this.confirm_discard_hunk(h, window, cx)),
                        )
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.set_hunk_hover(h, true, *hovered, cx)))
                        .tooltip(|_, cx| {
                            crate::view::tooltip(
                                "이 구간(빨갛게 강조된 부분)의 변경만 버립니다. 파일의 다른 변경은 그대로 남습니다. 되돌릴 수 없습니다.",
                                cx,
                            )
                        }))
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

    fn set_hunk_hover(&mut self, h: usize, discard: bool, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered {
            Some((h, discard))
        } else if self.hunk_hover == Some((h, discard)) {
            None
        } else {
            return;
        };
        if self.hunk_hover != next {
            self.hunk_hover = next;
            cx.notify();
        }
    }

    /// While a hunk button is hovered, tint every row of that hunk (accent for
    /// 준비/취소, red for 버리기) with a bar on the left, like a selection.
    fn with_hunk_hover(&self, ix: usize, row: AnyElement) -> AnyElement {
        let target = self.targets.get(ix).copied();
        let hunk = match target {
            Some(RowTarget::Hunk(h) | RowTarget::Line(h, _)) => h,
            _ => return row,
        };
        let Some((_, discard)) = self.hunk_hover.filter(|(hh, _)| *hh == hunk) else { return row };
        let base = if discard { theme::danger() } else { theme::accent() };
        let mut tint = base;
        tint.a = if theme::is_dark() { 0.22 } else { 0.14 };
        let first = matches!(target, Some(RowTarget::Hunk(_)));
        let last = !matches!(self.targets.get(ix + 1), Some(RowTarget::Line(h, _)) if *h == hunk);
        let overlay = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(tint)
            .border_l_4()
            .border_color(base)
            .when(first, |d| d.border_t_1())
            .when(last, |d| d.border_b_1());
        div().relative().w_full().child(row).child(overlay).into_any_element()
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

    /// "선택한 줄 준비 (n)" / "선택한 줄 취소 (n)" and "선택 해제" for the diff header.
    pub(super) fn picked_lines_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.picked_rows.is_empty() || self.patch.is_none() {
            return None;
        }
        let staged = self.picked_staged()?;
        let n = self.picked_rows.len();
        let label: SharedString = format!("{} ({n})", if staged { "선택한 줄 취소" } else { "선택한 줄 준비" }).into();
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
            "이 구간의 변경을 버릴까요?",
            Some("파일의 이 부분이 마지막으로 준비하거나 커밋한 상태로 돌아갑니다. 되돌릴 수 없습니다."),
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
) -> gpui::Stateful<gpui::Div> {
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
