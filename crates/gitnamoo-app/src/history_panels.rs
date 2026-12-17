//! Commits screen panels over the repository view: a file's history, who
//! changed each line (blame), and the HEAD reflog ("작업 기록").

use gitnamoo_core::undo::{self, ReflogEntry};

use super::history_extras::UndoPlan;
use super::history_search::ShowReflog;
use super::*;
use crate::file_tools::{BlameView, FileHistoryView, FileTool, FileToolEvent};

pub(crate) enum Panel {
    /// 파일 이력 or 줄마다 작성자, shown in the inspector's 코드 tab.
    File(FileTool),
    Reflog(Option<Result<Arc<[ReflogEntry]>, String>>),
}

impl RepoView {
    /// Route a file tool's events: close it, jump to a commit, open a tab.
    fn on_file_tool(&mut self, ev: &FileToolEvent, cx: &mut Context<Self>) {
        match ev {
            FileToolEvent::Close => self.close_panel(cx),
            FileToolEvent::GoTo(id) => self.go_to_commit(*id, cx),
            FileToolEvent::OpenCommit(id) => self.open_commit_tab(*id, cx),
        }
    }

    /// 파일 이력: shown in the 코드 tab's code area (the file list stays).
    pub(super) fn open_file_history(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let view = cx.new(|cx| FileHistoryView::new(workdir, path, cx));
        let sub = cx.subscribe(&view, |this, _, ev: &FileToolEvent, cx| this.on_file_tool(ev, cx));
        self.inspector_tab = InspectorTab::Code;
        self.hx.panel = Some(Panel::File(FileTool::History { view, _sub: sub }));
        cx.notify();
    }

    /// 줄마다 작성자 at `rev`: takes the code view's place in the 코드 tab.
    pub(super) fn open_blame(&mut self, path: String, rev: ObjectId, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let view = cx.new(|cx| BlameView::new(workdir, path, Some(rev), cx));
        let sub = cx.subscribe(&view, |this, _, ev: &FileToolEvent, cx| this.on_file_tool(ev, cx));
        self.inspector_tab = InspectorTab::Code;
        self.hx.panel = Some(Panel::File(FileTool::Blame { view, _sub: sub }));
        cx.notify();
    }

    /// The 작업 기록 panel is showing on the right.
    pub(super) fn reflog_open(&self) -> bool {
        matches!(self.hx.panel, Some(Panel::Reflog(_)))
    }

    /// Show or hide 작업 기록 on the right (it takes the terminal's place while open).
    pub(super) fn show_reflog(&mut self, _: &ShowReflog, _: &mut Window, cx: &mut Context<Self>) {
        if self.reflog_open() {
            self.hx.panel = None;
            cx.notify();
            return;
        }
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        // One panel on the right at a time (the terminal's shells keep running).
        self.terminal_open = false;
        self.hx.panel = Some(Panel::Reflog(None));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { undo::reflog(&workdir, 30) }).await;
            this.update(cx, |this, cx| {
                if let Some(Panel::Reflog(r)) = &mut this.hx.panel {
                    *r = Some(res.map(Into::into).map_err(|e| format!("{e:#}")));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn reset_to_reflog(&mut self, e: &ReflogEntry, window: &mut Window, cx: &mut Context<Self>) {
        let target = e.id.to_string();
        let cur = self.head_branch.clone().unwrap_or_else(|| "HEAD".into());
        let msg = format!("'{cur}'을(를) {}(으)로 리셋할까요?", &target[..7]);
        let detail = "그 시점의 커밋으로 브랜치를 옮깁니다. 작업 중인 변경은 그대로 두며, 겹치는 파일이 있으면 Git이 멈추고 알려 줍니다.";
        self.confirm(msg, detail, "이 시점으로 리셋", window, cx, move |this, cx| {
            this.hx.panel = None;
            this.run_git_undoable("작업 기록으로 리셋", UndoPlan::Head(undo::Mode::Keep), move |wd| undo::reset_keep(wd, &target), cx);
        });
    }

    /// Leave 파일 이력 / 줄마다 작성자 (when another commit is picked, its files show again).
    pub(super) fn close_file_tool(&mut self) {
        if matches!(self.hx.panel, Some(Panel::File(_))) {
            self.hx.panel = None;
        }
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.hx.panel = None;
        cx.notify();
    }

    /// "커밋 목록에서 보기" from a code tab: show the commits and select `id`.
    pub fn show_commit_in_list(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        self.go_to_commit(id, cx);
        cx.notify();
    }

    /// "커밋 정보 보기": the workspace opens the commit in a tab of its own.
    pub(super) fn open_commit_tab(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        if let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) {
            cx.emit(crate::commit_tab::OpenCommit(workdir, id));
        }
    }

    /// Close the panel and select `id` in the commit list.
    pub(super) fn go_to_commit(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        self.hx.panel = None;
        if self.history.as_ref().and_then(|h| h.row_of(&id)).is_none() {
            self.message = Some("이 커밋은 지금 커밋 목록에 없습니다".into());
            cx.notify();
            return;
        }
        self.hx.search = None;
        self.jump_to(id, cx);
    }

    /// The 코드 tab's code side while 파일 이력 / 줄마다 작성자 is open (the file list stays).
    pub(super) fn file_tool_view(&self) -> Option<AnyElement> {
        let Some(Panel::File(tool)) = &self.hx.panel else { return None };
        Some(div().flex().flex_1().min_w_0().h_full().child(tool.render()).into_any_element())
    }

    fn render_reflog(&self, entries: Option<&Result<Arc<[ReflogEntry]>, String>>, cx: &mut Context<Self>) -> AnyElement {
        let entries = match entries {
            None => return message_body("불러오는 중…"),
            Some(Err(e)) => return message_body(e.clone()),
            Some(Ok(e)) if e.is_empty() => return message_body("아직 기록이 없습니다"),
            Some(Ok(e)) => e.clone(),
        };
        let now = date::now();
        let busy = self.busy.is_some();
        let mut list = div().id("reflog-list").flex().flex_col().size_full().overflow_y_scroll();
        for (i, e) in entries.iter().enumerate() {
            let entry = e.clone();
            list = list.child(
                div()
                    .id(("reflog-row", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(6.))
                    .border_b_1()
                    .border_color(theme::border())
                    .text_sm()
                    .hover(|s| s.bg(theme::hover()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(div().truncate().child(e.message.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(div().font_family(theme::MONO).child(e.id.to_hex_with_len(7).to_string()))
                                    .child(date::format_list(e.time, now)),
                            ),
                    )
                    .child(small_button(
                        SharedString::from(format!("reflog-reset-{i}")),
                        if i == 0 { "지금 위치" } else { "이 시점으로" },
                        busy || i == 0,
                        cx.listener(move |this, _, window, cx| this.reset_to_reflog(&entry, window, cx)),
                    )),
            );
        }
        list.into_any_element()
    }
}

impl RepoView {
    /// 작업 기록 as a panel on the right of the repository view.
    pub(super) fn render_reflog_sidebar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Panel::Reflog(r)) = &self.hx.panel else { return None };
        let body = self.render_reflog(r.as_ref(), cx);
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(theme::bg())
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .pl_3()
                        .pr_2()
                        .py_2()
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(theme::border())
                        .bg(theme::sidebar_bg())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pt(px(4.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("작업 기록"))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .whitespace_normal()
                                        .child("HEAD가 옮겨 다닌 최근 30개 기록입니다. 고른 시점으로 지금 브랜치를 리셋합니다."),
                                ),
                        )
                        .child(crate::modal::close_icon("reflog-close", cx.listener(|this, _, _, cx| this.close_panel(cx)))),
                )
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element(),
        )
    }
}

/// Closes an overlay (from its button or a click outside it).
pub(super) type OnClose = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// A large panel over the repository view (see `modal::Modal::panel`).
pub(super) fn overlay_card(
    id: &'static str,
    title: String,
    subtitle: String,
    body: AnyElement,
    on_close: OnClose,
) -> AnyElement {
    crate::modal::Modal::panel(id, title, body, on_close).subtitle(subtitle).render()
}

pub(super) fn message_body(text: impl Into<SharedString>) -> AnyElement {
    div()
        .size_full()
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
