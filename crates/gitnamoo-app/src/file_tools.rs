//! "파일 이력" and "줄마다 작성자" for one file, shown in place: in the commits
//! screen's 코드 tab and in 작업사항. Each is its own view so both screens can
//! embed it; the parent closes it, jumps to a commit or opens a tab on request.

use std::path::PathBuf;
use std::sync::Arc;

use gitnamoo_core::history::{self, Blame, FileLogEntry};
use gitnamoo_core::{ObjectId, date};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window, div, prelude::*, px,
    svg, uniform_list,
};

use crate::code_view::{CodeSpec, CodeView};
use crate::view::DIFF_ROW_H;
use crate::{icons, scrollbar, theme};

/// Most commits listed in a file's history.
const FILE_LOG_LIMIT: usize = 2000;

pub enum FileToolEvent {
    Close,
    /// Show this commit in the commit list.
    GoTo(ObjectId),
    /// "커밋 정보 보기": open the commit in a tab of its own.
    OpenCommit(ObjectId),
}

/// The ✕ in a tool's title bar closes it; Esc does the same (routed by the parent).
fn title_bar(
    icon: &'static str,
    title: &'static str,
    subtitle: String,
    on_close: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(32.))
        .pl_3()
        .pr_1p5()
        .flex_shrink_0()
        .border_b_1()
        .border_color(theme::border())
        .bg(theme::sidebar_bg())
        .text_xs()
        .child(svg().path(icon).size(px(13.)).flex_shrink_0().text_color(theme::text_muted()))
        .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .text_color(theme::text_muted())
                .child(subtitle),
        )
        .child(
            div()
                .id("file-tool-close")
                .size(px(24.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .tooltip(|_, cx| crate::view::tooltip("닫기 (Esc)", cx))
                .child(svg().path(icons::CLOSE).size(px(11.)).text_color(theme::text_muted()))
                .on_click(move |_, _, cx| on_close(cx)),
        )
}

/// Hover label with owned text.
struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().max_w(px(420.)).px_2().py_1().rounded_md().bg(theme::text()).text_xs().text_color(theme::on_accent()).shadow_md().child(self.0.clone())
    }
}

pub fn text_tooltip(text: impl Into<SharedString>, cx: &mut App) -> gpui::AnyView {
    let text = text.into();
    cx.new(|_| TextTooltip(text)).into()
}

fn message(text: impl Into<SharedString>) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .text_sm()
        .text_color(theme::text_muted())
        .whitespace_normal()
        .child(text.into())
        .into_any_element()
}

/// Commits that changed a file (following renames); the picked one's change
/// shows in `code`, which the parent places next to this list.
pub struct FileHistoryView {
    workdir: PathBuf,
    path: String,
    entries: Option<Result<Arc<[FileLogEntry]>, String>>,
    selected: Option<usize>,
    /// The picked commit's change, drawn under this view's own title bar.
    code: Entity<CodeView>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<FileToolEvent> for FileHistoryView {}

impl FileHistoryView {
    pub fn new(workdir: PathBuf, path: String, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| CodeView::new(false, cx).without_toolbar());
        let (wd, p) = (workdir.clone(), path.clone());
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { history::file_log(&wd, &p, FILE_LOG_LIMIT) }).await;
            this.update(cx, |this, cx| {
                let empty = res.as_ref().is_ok_and(|l| l.is_empty());
                this.entries = Some(res.map(Into::into).map_err(|e| format!("{e:#}")));
                if !empty {
                    this.select(0, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self { workdir, path, entries: None, selected: None, code, scroll: UniformListScrollHandle::new() }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Ok(entries)) = &self.entries else { return };
        let Some(e) = entries.get(ix) else { return };
        self.selected = Some(ix);
        let spec = CodeSpec { workdir: self.workdir.clone(), commit: e.id, parent: e.parent, file: e.file.clone(), work: None };
        self.code.update(cx, |v, cx| v.set_spec(Some(spec), cx));
        cx.notify();
    }
}

impl Render for FileHistoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let close = cx.entity().downgrade();
        // One title bar over the list and the code; ✕ closes 파일 이력.
        let title = title_bar(icons::HISTORY, "파일 이력", self.path.clone(), move |cx| {
            close.update(cx, |_, cx| cx.emit(FileToolEvent::Close)).ok();
        });
        let root = div().flex().flex_col().size_full().child(title);
        let entries = match &self.entries {
            None => return root.child(message("불러오는 중…")),
            Some(Err(e)) => return root.child(message(e.clone())),
            Some(Ok(e)) if e.is_empty() => return root.child(message("지금 브랜치에서 이 파일을 바꾼 커밋이 없습니다")),
            Some(Ok(e)) => e.clone(),
        };
        let selected = self.selected;
        let now = date::now();
        let count = entries.len();
        let list_entries = entries.clone();
        let list = uniform_list(
            "file-history",
            count,
            cx.processor(move |_this, range: std::ops::Range<usize>, _w, cx| {
                range
                    .map(|i| {
                        let e = &list_entries[i];
                        let sel = selected == Some(i);
                        let id = e.id;
                        let group = SharedString::from(format!("fh-group-{i}"));
                        let info = div()
                            .id(("fh-info", i))
                            .flex_shrink_0()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .invisible()
                            .when(sel, |d| d.visible())
                            .group_hover(group.clone(), |s| s.visible())
                            .hover(|s| s.bg(theme::hover()))
                            .tooltip(|_, cx| crate::view::tooltip("커밋 정보 보기: 이 커밋을 새 탭에서 엽니다", cx))
                            .child(svg().path(icons::INFO).size(px(14.)).text_color(theme::text_soft()))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.emit(FileToolEvent::OpenCommit(id));
                            }));
                        let text = div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(2.))
                            .child(div().text_sm().truncate().child(e.summary.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(div().font_family(theme::MONO).child(e.id.to_hex_with_len(7).to_string()))
                                    .child(div().min_w_0().truncate().child(e.author.clone()))
                                    .child(div().flex_shrink_0().child(date::format_list(e.time, now)))
                                    .when(e.file.old_path.is_some(), |d| {
                                        d.child(div().flex_shrink_0().text_color(theme::change_renamed()).child("이름 바뀜"))
                                    }),
                            );
                        div()
                            .id(("fh-row", i))
                            .group(group)
                            .w_full()
                            .h(px(44.))
                            .pl_3()
                            .pr_1p5()
                            .flex()
                            .items_center()
                            .gap_1()
                            .cursor_pointer()
                            .border_b_1()
                            .border_color(theme::border())
                            .when(sel, |d| d.bg(theme::selection()))
                            .when(!sel, |d| d.hover(|s| s.bg(theme::hover())))
                            .child(text)
                            .child(info)
                            .on_click(cx.listener(move |this, _, _, cx| this.select(i, cx)))
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .w_full()
        .flex_1();
        let picked = selected.and_then(|i| entries.get(i)).map(|e| e.id);
        let left = div()
            .flex()
            .flex_col()
            .w(px(300.))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(theme::border())
            .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(28.))
                .pl_3()
                .pr_1()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme::border())
                .text_xs()
                .text_color(theme::text_muted())
                .child(if count >= FILE_LOG_LIMIT { format!("최근 커밋 {count}개") } else { format!("커밋 {count}개") })
                .when_some(picked, |d, id| {
                    d.child(crate::changes::small_button(
                        "fh-goto".into(),
                        "커밋 목록에서 보기",
                        false,
                        cx.listener(move |_, _, _, cx| cx.emit(FileToolEvent::GoTo(id))),
                    ))
                }),
        )
            .child(scrollbar::with_vertical("fh-sb", list, scrollbar::base(&self.scroll)));
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(left)
                .child(div().flex().flex_col().flex_1().min_w_0().h_full().child(self.code.clone())),
        )
    }
}

/// Who last changed each line: at a commit, or (`rev` None) the working
/// folder's version, where lines not committed yet are marked so.
pub struct BlameView {
    path: String,
    rev: Option<ObjectId>,
    blame: Option<Result<Arc<Blame>, String>>,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<FileToolEvent> for BlameView {}

impl BlameView {
    pub fn new(workdir: PathBuf, path: String, rev: Option<ObjectId>, cx: &mut Context<Self>) -> Self {
        let p = path.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    match rev {
                        Some(rev) => history::blame(&workdir, rev, &p),
                        None => history::blame_worktree(&workdir, &p),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.blame = Some(res.map(Arc::new).map_err(|e| format!("{e:#}")));
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self { path, rev, blame: None, scroll: UniformListScrollHandle::new() }
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}

impl Render for BlameView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let close = cx.entity().downgrade();
        let subtitle = match self.rev {
            Some(rev) => format!("{} @ {}", self.path, rev.to_hex_with_len(7)),
            None => format!("{} · 작업 폴더", self.path),
        };
        let title = title_bar(icons::BLAME, "줄마다 작성자", subtitle, move |cx| {
            close.update(cx, |_, cx| cx.emit(FileToolEvent::Close)).ok();
        });
        let root = div().flex().flex_col().size_full().child(title);
        let blame = match &self.blame {
            None => return root.child(message("불러오는 중…")),
            Some(Err(e)) => return root.child(message(e.clone())),
            Some(Ok(bl)) if bl.lines.is_empty() => return root.child(message("빈 파일입니다")),
            Some(Ok(bl)) => bl.clone(),
        };
        let now = date::now();
        let count = blame.lines.len();
        let longest = blame.lines.iter().enumerate().max_by_key(|(_, l)| l.1.len()).map(|(i, _)| i);
        let list = uniform_list(
            "blame-lines",
            count,
            cx.processor(move |_this, range: std::ops::Range<usize>, _w, cx| {
                range
                    .map(|i| {
                        let start = blame.starts_group(i);
                        let c = blame.commit_of(i);
                        let uncommitted = c.is_some_and(|c| c.is_uncommitted());
                        let id = c.filter(|c| !c.is_uncommitted()).map(|c| c.id);
                        let gutter = div()
                            .id(("blame-who", i))
                            .w(px(280.))
                            .flex_shrink_0()
                            .h_full()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .bg(theme::code_gutter_bg())
                            .border_r_1()
                            .border_color(theme::border())
                            .text_color(theme::text_muted())
                            .when(start && uncommitted, |d| d.child(div().text_color(theme::accent()).child("아직 커밋하지 않은 변경")))
                            .when(start && !uncommitted, |d| {
                                let (author, when, hex, summary) = c
                                    .map(|c| (c.author.clone(), date::format_list(c.time, now), c.id.to_hex_with_len(7).to_string(), c.summary.clone()))
                                    .unwrap_or_default();
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme::accent()))
                                    .child(div().w(px(56.)).flex_shrink_0().font_family(theme::MONO).child(hex))
                                    .child(div().w(px(84.)).flex_shrink_0().truncate().child(author))
                                    .child(div().flex_1().min_w_0().truncate().child(when))
                                    .tooltip(move |_, cx| text_tooltip(summary.clone(), cx))
                                    .when_some(id, |d, id| d.on_click(cx.listener(move |_, _, _, cx| cx.emit(FileToolEvent::GoTo(id)))))
                            });
                        let (_, text) = &blame.lines[i];
                        div()
                            .id(("blame-row", i))
                            .flex()
                            .min_w_full()
                            .h(px(DIFF_ROW_H))
                            .items_center()
                            .font_family(theme::MONO)
                            .text_xs()
                            .whitespace_nowrap()
                            .when(start && i > 0, |d| d.border_t_1().border_color(theme::border()))
                            .child(gutter)
                            .child(div().w(px(48.)).flex_shrink_0().pr_2().flex().justify_end().text_color(theme::text_muted()).child((i + 1).to_string()))
                            .child(div().flex_shrink_0().pr_4().child(text.to_string()))
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(longest)
        .track_scroll(&self.scroll)
        .flex_1();
        let handle = scrollbar::base(&self.scroll);
        root.child(
            div()
                .h(px(28.))
                .px_3()
                .flex()
                .items_center()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme::border())
                .text_xs()
                .text_color(theme::text_muted())
                .truncate()
                .child("같은 커밋에서 바뀐 줄은 묶어서 한 번만 표시합니다. 왼쪽 칸을 누르면 그 커밋으로 이동합니다."),
        )
        .child(scrollbar::with_vertical("blame-sb", list, handle.clone()).child(scrollbar::Scrollbar::horizontal("blame-hsb", handle)))
    }
}

/// A file tool shown in place, with the subscription that routes its events.
pub enum FileTool {
    History { view: Entity<FileHistoryView>, _sub: Subscription },
    Blame { view: Entity<BlameView>, _sub: Subscription },
}

impl FileTool {
    /// The tool filling a code area, under its own title bar.
    pub fn render(&self) -> AnyElement {
        match self {
            FileTool::History { view, .. } => div().flex().flex_col().flex_1().min_h_0().size_full().child(view.clone()).into_any_element(),
            FileTool::Blame { view, .. } => div().flex().flex_col().flex_1().min_h_0().size_full().child(view.clone()).into_any_element(),
        }
    }

    pub fn path<'a>(&self, cx: &'a App) -> &'a str {
        match self {
            FileTool::History { view: v, .. } => v.read(cx).path(),
            FileTool::Blame { view: v, .. } => v.read(cx).path(),
        }
    }
}
