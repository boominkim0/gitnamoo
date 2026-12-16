//! Conflict resolution in the 작업사항 screen: the "충돌 N개" band with the
//! operation in progress, per-file side buttons, "계속하기"/"그만두기", and the
//! colour-coded conflict regions of the picked file.

use std::sync::Arc;

use gitnamoo_core::conflict::{self, Operation, Pick, Segment, Side};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, PromptLevel, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px, uniform_list,
};

use super::{ChangesEvent, ChangesView, Pick as FilePick, accent_button, small_button};
use crate::view::DIFF_ROW_H;
use crate::{scrollbar, theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Common,
    /// `<<<<<<<` line of region n: carries the pick buttons.
    OursMarker(usize),
    Ours,
    BaseMarker,
    Base,
    Separator,
    Theirs,
    TheirsMarker,
}

#[derive(Clone, Debug)]
struct Row {
    kind: RowKind,
    text: SharedString,
}

/// Conflict regions of one file, flattened into display rows.
#[derive(Clone, Debug)]
pub(super) struct ConflictDoc {
    path: String,
    rows: Arc<[Row]>,
    regions: usize,
    /// Shown instead of rows when the file cannot be split into regions.
    note: Option<&'static str>,
}

fn doc_rows(segments: &[Segment]) -> Vec<Row> {
    let line = |kind, s: &String| Row { kind, text: s.trim_end_matches(['\n', '\r']).replace('\t', "    ").into() };
    let mut rows = Vec::new();
    let mut n = 0;
    for seg in segments {
        match seg {
            Segment::Common(lines) => rows.extend(lines.iter().map(|l| line(RowKind::Common, l))),
            Segment::Conflict(r) => {
                rows.push(line(RowKind::OursMarker(n), &r.ours_marker));
                rows.extend(r.ours.iter().map(|l| line(RowKind::Ours, l)));
                if let Some((marker, lines)) = &r.base {
                    rows.push(line(RowKind::BaseMarker, marker));
                    rows.extend(lines.iter().map(|l| line(RowKind::Base, l)));
                }
                rows.push(line(RowKind::Separator, &r.separator));
                rows.extend(r.theirs.iter().map(|l| line(RowKind::Theirs, l)));
                rows.push(line(RowKind::TheirsMarker, &r.theirs_marker));
                n += 1;
            }
        }
    }
    rows
}

fn load_doc(workdir: &std::path::Path, path: &str) -> ConflictDoc {
    let empty = |note| ConflictDoc { path: path.to_string(), rows: Arc::from([]), regions: 0, note: Some(note) };
    let Ok(bytes) = std::fs::read(workdir.join(path)) else {
        return empty("한쪽에서 삭제된 파일입니다. 위 띠에서 남길 쪽을 고르세요.");
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return empty("텍스트 파일이 아니라 구간을 나눠 볼 수 없습니다. 위 띠에서 남길 쪽을 고르세요.");
    };
    let segments = conflict::parse_markers(&text);
    let regions = conflict::region_count(&segments);
    ConflictDoc {
        path: path.to_string(),
        rows: doc_rows(&segments).into(),
        regions,
        note: (regions == 0).then_some("충돌 표시가 남아 있지 않습니다. 내용을 확인한 뒤 \"해결됨 표시\"를 누르세요."),
    }
}

impl ChangesView {
    fn op_sides(&self) -> (&'static str, &'static str) {
        self.conflicts.op.unwrap_or(Operation::Merge).sides()
    }

    /// Read the conflicted file and show its regions.
    pub(super) fn load_conflict(&mut self, path: String, generation: u64, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        cx.spawn(async move |this, cx| {
            let doc = cx.background_executor().spawn(async move { load_doc(&workdir, &path) }).await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.set_diff(gitnamoo_core::cli::FileDiff::default());
                    this.conflict_doc = Some(doc);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// "계속하기" / "그만두기": runs the operation and reloads history.
    fn finish_op(&mut self, op: Operation, abort: bool, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if abort { conflict::abort_op(&workdir, op) } else { conflict::continue_op(&workdir, op) }
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = false;
                let name = op.name();
                match res {
                    Ok(()) => {
                        let msg = if abort { format!("{name}을(를) 그만뒀습니다") } else { format!("{name}을(를) 계속했습니다") };
                        cx.emit(ChangesEvent::HistoryChanged(msg.into()));
                    }
                    Err(e) => {
                        let log = format!("{e:#}");
                        let label = if abort { "그만두기" } else { "계속하기" };
                        this.error = Some(gitnamoo_core::guide::explain(label, &log).title.into());
                        cx.emit(ChangesEvent::Problem { op: label, log });
                    }
                }
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn confirm_abort(&mut self, op: Operation, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("{}을(를) 그만둘까요?", op.name()),
            Some("시작하기 전 상태로 돌아갑니다. 지금까지 해결한 내용은 사라집니다."),
            &["그만두기", "취소"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| this.finish_op(op, true, cx)).ok();
            }
        })
        .detach();
    }

    fn pick_conflict_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.pick = Some(FilePick::single(false, path.clone()));
        self.picked_rows.clear();
        self.load_diff(false, path, cx);
        cx.notify();
    }

    /// The band at the top of the screen while an operation or conflicts are pending.
    pub(super) fn conflict_band(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let st = &self.conflicts;
        if st.files.is_empty() && st.op.is_none() {
            return None;
        }
        let busy = self.busy;
        let (ours, theirs) = self.op_sides();
        let n = st.files.len();
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(34.))
            .px(px(12.))
            .text_size(px(12.))
            .when(n > 0, |d| {
                d.child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::danger()).child(format!("충돌 {n}개")))
            })
            .when_some(st.op, |d, op| d.child(div().font_weight(FontWeight::MEDIUM).child(op.label())))
            .child(div().flex_1().min_w_0().truncate().text_color(theme::text_muted()).child(if n > 0 {
                "파일마다 남길 쪽을 고르거나, 파일을 열어 구간마다 고른 뒤 \"해결됨 표시\"를 누르세요."
            } else {
                "충돌을 모두 해결했습니다. \"계속하기\"를 누르면 이어서 진행합니다."
            }))
            .when_some(st.op, |d, op| {
                d.child(small_button(
                    "op-abort".into(),
                    "그만두기",
                    busy,
                    cx.listener(move |this, _, window, cx| this.confirm_abort(op, window, cx)),
                ))
                .when(n == 0, |d| {
                    d.child(accent_button(
                        "op-continue".into(),
                        "계속하기".into(),
                        busy,
                        cx.listener(move |this, _, _, cx| this.finish_op(op, false, cx)),
                    ))
                })
            });

        let current = self.pick.as_ref().filter(|p| !p.staged).map(|p| p.primary.clone());
        let files = st.files.iter().enumerate().map(|(i, f)| {
            let selected = current.as_deref() == Some(f.path.as_str());
            let (p_open, p_ours, p_theirs, p_done) = (f.path.clone(), f.path.clone(), f.path.clone(), f.path.clone());
            div()
                .id(SharedString::from(format!("conflict-{i}")))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(28.))
                .px(px(12.))
                .text_size(px(12.))
                .cursor_pointer()
                .when(selected, |d| d.bg(theme::selection()))
                .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_conflict_file(p_open.clone(), cx)))
                .child(
                    div()
                        .w(px(22.))
                        .flex_shrink_0()
                        .font_family(theme::MONO)
                        .text_xs()
                        .text_color(theme::danger())
                        .child(f.kind.code()),
                )
                .child(div().flex_1().min_w_0().truncate().child(f.path.clone()))
                .child(div().flex_shrink_0().text_xs().text_color(theme::text_muted()).child(f.kind.describe(st.op)))
                .child(small_button(
                    SharedString::from(format!("conflict-ours-{i}")),
                    format!("{ours} 남기기"),
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let path = p_ours.clone();
                        this.run(move |wd| conflict::take_side(wd, &path, Side::Ours), false, window, cx);
                    }),
                ))
                .child(small_button(
                    SharedString::from(format!("conflict-theirs-{i}")),
                    format!("{theirs} 남기기"),
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let path = p_theirs.clone();
                        this.run(move |wd| conflict::take_side(wd, &path, Side::Theirs), false, window, cx);
                    }),
                ))
                .child(small_button(
                    SharedString::from(format!("conflict-done-{i}")),
                    "해결됨 표시",
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        let path = p_done.clone();
                        this.run(move |wd| conflict::mark_resolved(wd, &path), false, window, cx);
                    }),
                ))
        });

        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .w_full()
                .bg(theme::warn_bg())
                .border_b_1()
                .border_color(theme::border())
                .child(title)
                .when(n > 0, |d| {
                    d.child(
                        div()
                            .id("conflict-files")
                            .max_h(px(28. * 5.))
                            .overflow_y_scroll()
                            .bg(theme::bg())
                            .border_t_1()
                            .border_color(theme::border())
                            .children(files),
                    )
                })
                .into_any_element(),
        )
    }

    /// Right pane for a conflicted file: regions coloured by side, with pick buttons.
    pub(super) fn conflict_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(doc) = self.conflict_doc.clone() else { return div().into_any_element() };
        let (ours, theirs) = self.op_sides();
        let busy = self.busy;
        let summary = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(12.))
            .h(px(28.))
            .px(px(14.))
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::text_muted())
            .child(format!("충돌 구간 {}개", doc.regions))
            .child(legend(theme::diff_hunk_bg(), ours))
            .child(legend(theme::diff_later_bg(), theirs));
        if let Some(note) = doc.note.filter(|_| doc.rows.is_empty() || doc.regions == 0) {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(summary)
                .child(div().flex_1().flex().items_center().justify_center().px_4().text_color(theme::text_muted()).child(note))
                .into_any_element();
        }
        let rows = doc.rows.clone();
        let path = doc.path.clone();
        let list = uniform_list(
            "conflict-rows",
            rows.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _w, cx| {
                range
                    .map(|ix| {
                        let row = &rows[ix];
                        let bg = match row.kind {
                            RowKind::Ours | RowKind::OursMarker(_) => Some(theme::diff_hunk_bg()),
                            RowKind::Theirs | RowKind::TheirsMarker => Some(theme::diff_later_bg()),
                            RowKind::Base | RowKind::BaseMarker => Some(theme::sidebar_bg()),
                            RowKind::Separator => Some(theme::toolbar_bg()),
                            RowKind::Common => None,
                        };
                        let marker = !matches!(row.kind, RowKind::Common | RowKind::Ours | RowKind::Theirs | RowKind::Base);
                        let side = match row.kind {
                            RowKind::OursMarker(_) => Some(ours),
                            RowKind::BaseMarker => Some("원래"),
                            RowKind::TheirsMarker => Some(theirs),
                            _ => None,
                        };
                        let mut el = div()
                            .id(ix)
                            .relative()
                            .w_full()
                            .flex()
                            .items_center()
                            .h(px(DIFF_ROW_H))
                            .pl(px(14.))
                            .font_family(theme::MONO)
                            .text_xs()
                            .whitespace_nowrap()
                            .when_some(bg, |d, bg| d.bg(bg))
                            .when(marker, |d| d.text_color(theme::text_muted()))
                            .when_some(side, |d, side| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .mr(px(8.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_soft())
                                        .child(side),
                                )
                            })
                            .child(div().overflow_hidden().child(row.text.clone()));
                        if let RowKind::OursMarker(n) = row.kind {
                            let button = |label: &'static str, pick: Pick, key: &str| {
                                let path = path.clone();
                                super::lines::mini_button(
                                    SharedString::from(format!("region-{key}-{n}")),
                                    label,
                                    false,
                                    busy,
                                    cx.listener(move |this, _, window, cx| {
                                        let path = path.clone();
                                        this.run(move |wd| conflict::pick_region(wd, &path, n, pick), false, window, cx);
                                    }),
                                )
                            };
                            el = el.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right(px(10.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(button(ours, Pick::Ours, "ours"))
                                    .child(button(theirs, Pick::Theirs, "theirs"))
                                    .child(button("둘 다", Pick::Both, "both")),
                            );
                        }
                        el.into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.diff_scroll)
        .flex_1();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(summary)
            .child(scrollbar::with_vertical("conflict-rows-sb", list, scrollbar::base(&self.diff_scroll)))
            .into_any_element()
    }
}

fn legend(color: gpui::Rgba, label: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(div().size(px(10.)).rounded(px(2.)).bg(color).border_1().border_color(theme::border()))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_regions() {
        let segs = conflict::parse_markers("a\n<<<<<<< HEAD\nx\n||||||| base\no\n=======\ny\n>>>>>>> b\nz\n");
        let kinds: Vec<RowKind> = doc_rows(&segs).iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                RowKind::Common,
                RowKind::OursMarker(0),
                RowKind::Ours,
                RowKind::BaseMarker,
                RowKind::Base,
                RowKind::Separator,
                RowKind::Theirs,
                RowKind::TheirsMarker,
                RowKind::Common,
            ]
        );
        assert_eq!(doc_rows(&segs)[2].text.as_ref(), "x");
    }
}
