//! One commit in a tab of its own ("커밋 정보 보기" in 파일 이력): its message,
//! author, dates and parents with the changed files on the left, and the picked
//! file's change on the right.

use std::path::PathBuf;
use std::sync::Arc;

use gitnamoo_core::cli::{self, FileChange};
use gitnamoo_core::repo::CommitDetail;
use gitnamoo_core::{ObjectId, date};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseMoveEvent, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window, div, prelude::*, px,
};

use crate::CopyText;
use crate::code_view::{CodeSpec, CodeView, OpenInTab};
use crate::selection::{Doc, SelectHost, Selection};
use crate::theme;

/// Ask the workspace to open commit `.1` of the repository at `.0` in a tab.
pub struct OpenCommit(pub PathBuf, pub ObjectId);

/// The commit and the files it changed, once loaded.
type Loaded = Result<(CommitDetail, Arc<[FileChange]>), String>;

pub struct CommitTab {
    workdir: PathBuf,
    id: ObjectId,
    loaded: Option<Loaded>,
    selected_file: Option<usize>,
    code: Entity<CodeView>,
    selection: Selection,
    focus: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<OpenInTab> for CommitTab {}

impl SelectHost for CommitTab {
    fn selection(&mut self) -> &mut Selection {
        &mut self.selection
    }
}

impl Focusable for CommitTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CommitTab {
    pub fn new(workdir: PathBuf, id: ObjectId, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| CodeView::new(false, cx));
        let sub = cx.subscribe(&code, |_, _, ev: &OpenInTab, cx| cx.emit(OpenInTab(ev.0.clone(), ev.1)));
        let wd = workdir.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let detail = gitnamoo_core::Repo::open(&wd)?.detail(id)?;
                    let files = cli::commit_files(&wd, id, detail.parents.first().copied())?;
                    anyhow::Ok((detail, Arc::<[FileChange]>::from(files)))
                })
                .await;
            this.update(cx, |this, cx| {
                let first = res.as_ref().is_ok_and(|(_, f)| !f.is_empty());
                this.loaded = Some(res.map_err(|e| format!("{e:#}")));
                if first {
                    this.select_file(0, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self {
            workdir,
            id,
            loaded: None,
            selected_file: None,
            code,
            selection: Selection::new(gpui::UniformListScrollHandle::new(), 20.),
            focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    pub fn title(&self) -> String {
        let hex = self.id.to_hex_with_len(7);
        match &self.loaded {
            Some(Ok((d, _))) => {
                let subject: String = d.message.lines().next().unwrap_or("").chars().take(24).collect();
                format!("{hex} {subject}")
            }
            _ => format!("커밋 {hex}"),
        }
    }

    fn select_file(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(Ok((d, files))) = &self.loaded else { return };
        let Some(file) = files.get(ix).cloned() else { return };
        self.selected_file = Some(ix);
        let spec = CodeSpec { workdir: self.workdir.clone(), commit: d.id, parent: d.parents.first().copied(), file, work: None };
        self.code.update(cx, |v, cx| v.set_spec(Some(spec), cx));
        cx.notify();
    }

    /// Selectable text: the next selection document after `n`.
    fn sel(&self, n: &mut u32, text: impl Into<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        *n += 1;
        self.selection.text(Doc::Info(*n), 0, text, cx)
    }

    fn copy_text(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.selection.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
        }
    }

    fn render_info(&self, d: &CommitDetail, files: &Arc<[FileChange]>, cx: &mut Context<Self>) -> AnyElement {
        let mut n = 0u32;
        let row = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .gap_3()
                .py(px(3.))
                .child(div().w(px(56.)).flex_shrink_0().text_color(theme::text_muted()).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let subject = self.sel(&mut n, d.message.lines().next().unwrap_or("").to_string(), cx);
        let body = d.message.lines().skip(1).collect::<Vec<_>>().join("\n").trim().to_string();
        let same_committer = d.committer == d.author && d.committer_time == d.author_time;
        let mut rows = div()
            .flex()
            .flex_col()
            .child(row("커밋", div().font_family(theme::MONO).text_xs().child(self.sel(&mut n, d.id.to_string(), cx)).into_any_element()))
            .child(row(
                "작성자",
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(crate::view::avatar(&d.author, &d.author_email, 20., cx))
                    .child(self.sel(&mut n, format!("{} <{}>", d.author, d.author_email), cx))
                    .into_any_element(),
            ))
            .child(row("작성일", self.sel(&mut n, date::format_full_kst(d.author_time.0), cx)));
        if !same_committer {
            rows = rows
                .child(row("커미터", self.sel(&mut n, d.committer.clone(), cx)))
                .child(row("커밋일", self.sel(&mut n, date::format_full_kst(d.committer_time.0), cx)));
        }
        if !d.parents.is_empty() {
            let parents = d.parents.iter().map(|p| p.to_hex_with_len(10).to_string()).collect::<Vec<_>>().join("  ");
            rows = rows.child(row("부모", div().font_family(theme::MONO).text_xs().child(self.sel(&mut n, parents, cx)).into_any_element()));
        }
        let has_body = !body.is_empty();
        let body_el = self.sel(&mut n, body, cx);

        let selected = self.selected_file;
        let file_rows = files.iter().enumerate().map(|(i, f)| {
            let sel = selected == Some(i);
            div()
                .id(("commit-tab-file", i))
                .flex()
                .items_center()
                .gap_2()
                .h(px(24.))
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .when(sel, |d| d.bg(theme::selection()))
                .when(!sel, |d| d.hover(|s| s.bg(theme::hover())))
                .child(
                    div()
                        .w(px(14.))
                        .flex_shrink_0()
                        .font_family(theme::MONO)
                        .text_xs()
                        .text_color(crate::view::change_color(f.kind))
                        .child(f.kind.letter()),
                )
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis_start().child(f.path.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.select_file(i, cx)))
        });

        div()
            .id("commit-tab-info")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .text_color(theme::text_soft())
            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).whitespace_normal().child(subject))
            .child(rows)
            .when(has_body, |el| el.child(div().p_3().rounded_md().bg(theme::sidebar_bg()).whitespace_normal().child(body_el)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(theme::text_muted()).child(format!("바뀐 파일 {}개", files.len())))
                    .children(file_rows),
            )
            .into_any_element()
    }
}

impl Render for CommitTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selection.begin_frame();
        let body: AnyElement = match &self.loaded {
            None => message("불러오는 중…"),
            Some(Err(e)) => message(e.clone()),
            Some(Ok((d, files))) => {
                let (d, files) = (d.clone(), files.clone());
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(px(380.))
                            .flex_shrink_0()
                            .h_full()
                            .border_r_1()
                            .border_color(theme::border())
                            .child(self.render_info(&d, &files, cx)),
                    )
                    .child(div().flex().flex_col().flex_1().min_w_0().h_full().child(self.code.clone()))
                    .into_any_element()
            }
        };
        div()
            .key_context("CommitTab")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::copy_text))
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selection.clear() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.selection.drag_to(ev.position) {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selection.end_drag()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.selection.end_drag()))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .child(body)
    }
}

fn message(text: impl Into<SharedString>) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_sm()
        .text_color(theme::text_muted())
        .child(text.into())
        .into_any_element()
}
