//! Commits screen panels over the repository view: a file's history, who
//! changed each line (blame), and the HEAD reflog ("작업 기록").

use gitnamoo_core::history::{self, Blame, FileLogEntry};
use gitnamoo_core::undo::{self, ReflogEntry};

use super::history_extras::UndoPlan;
use super::history_search::ShowReflog;
use super::*;

pub(crate) enum Panel {
    FileHistory(FileHistory),
    Blame(BlamePanel),
    Reflog(Option<Result<Arc<[ReflogEntry]>, String>>),
}

pub(crate) struct FileHistory {
    path: String,
    entries: Option<Result<Arc<[FileLogEntry]>, String>>,
    selected: Option<usize>,
    code: Entity<CodeView>,
    scroll: UniformListScrollHandle,
    _sub: Subscription,
}

pub(crate) struct BlamePanel {
    path: String,
    rev: ObjectId,
    blame: Option<Result<Arc<Blame>, String>>,
    scroll: UniformListScrollHandle,
}

/// Most commits listed in a file's history.
const FILE_LOG_LIMIT: usize = 2000;

impl RepoView {
    pub(super) fn open_file_history(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let code = cx.new(|cx| CodeView::new(false, cx));
        let sub = cx.subscribe(&code, |_, _, ev: &OpenInTab, cx| cx.emit(OpenInTab(ev.0.clone(), ev.1)));
        self.hx.panel = Some(Panel::FileHistory(FileHistory {
            path: path.clone(),
            entries: None,
            selected: None,
            code,
            scroll: UniformListScrollHandle::new(),
            _sub: sub,
        }));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let res = cx.background_executor().spawn(async move { history::file_log(&workdir, &p, FILE_LOG_LIMIT) }).await;
            this.update(cx, |this, cx| {
                let Some(Panel::FileHistory(f)) = this.hx.panel.as_mut() else { return };
                if f.path != path {
                    return;
                }
                let empty = res.as_ref().is_ok_and(|l| l.is_empty());
                f.entries = Some(res.map(Into::into).map_err(|e| format!("{e:#}")));
                if !empty {
                    this.select_file_history(0, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_file_history(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let Some(Panel::FileHistory(f)) = &mut self.hx.panel else { return };
        let Some(Ok(entries)) = &f.entries else { return };
        let Some(e) = entries.get(ix) else { return };
        f.selected = Some(ix);
        let spec = CodeSpec { workdir, commit: e.id, parent: e.parent, file: e.file.clone() };
        f.code.update(cx, |v, cx| v.set_spec(Some(spec), cx));
        cx.notify();
    }

    pub(super) fn open_blame(&mut self, path: String, rev: ObjectId, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        self.hx.panel = Some(Panel::Blame(BlamePanel { path: path.clone(), rev, blame: None, scroll: UniformListScrollHandle::new() }));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let res = cx.background_executor().spawn(async move { history::blame(&workdir, rev, &p) }).await;
            this.update(cx, |this, cx| {
                if let Some(Panel::Blame(b)) = &mut this.hx.panel
                    && b.path == path
                    && b.rev == rev
                {
                    b.blame = Some(res.map(Arc::new).map_err(|e| format!("{e:#}")));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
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

    /// "이력" / "작성자" buttons for the selected file in the inspector's 코드 tab.
    pub(super) fn render_file_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (Some(f), Some(d)) = (self.selected_file.and_then(|i| self.files.get(i)), &self.detail) else { return Vec::new() };
        let path = f.path.clone();
        let mut out = vec![
            small_button("file-history".into(), "파일 이력", false, cx.listener(move |this, _, _, cx| this.open_file_history(path.clone(), cx)))
                .into_any_element(),
        ];
        if f.kind != cli::ChangeKind::Deleted {
            let (path, id) = (f.path.clone(), d.id);
            out.push(
                small_button("file-blame".into(), "줄마다 작성자", false, cx.listener(move |this, _, _, cx| this.open_blame(path.clone(), id, cx)))
                    .into_any_element(),
            );
        }
        out
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.hx.panel = None;
        cx.notify();
    }

    /// Close the panel and select `id` in the commit list.
    fn go_to_commit(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        self.hx.panel = None;
        if self.history.as_ref().and_then(|h| h.row_of(&id)).is_none() {
            self.message = Some("이 커밋은 지금 커밋 목록에 없습니다".into());
            cx.notify();
            return;
        }
        self.hx.search = None;
        self.jump_to(id, cx);
    }

    pub(super) fn render_history_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.hx.panel.as_ref()?;
        let (title, subtitle, body): (String, String, AnyElement) = match panel {
            Panel::FileHistory(f) => ("파일 이력".into(), f.path.clone(), self.render_file_history(f, cx)),
            Panel::Blame(b) => (
                "줄마다 작성자 보기".into(),
                format!("{} @ {}", b.path, b.rev.to_hex_with_len(7)),
                self.render_blame(b, cx),
            ),
            // Shown on the right instead (render_reflog_sidebar).
            Panel::Reflog(_) => return None,
        };
        let view = cx.entity().downgrade();
        let close = std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| this.close_panel(cx)).ok();
        });
        Some(overlay_card("history-panel", title, subtitle, body, close))
    }

    fn render_file_history(&self, f: &FileHistory, cx: &mut Context<Self>) -> AnyElement {
        let entries = match &f.entries {
            None => return message_body("불러오는 중…"),
            Some(Err(e)) => return message_body(e.clone()),
            Some(Ok(e)) if e.is_empty() => return message_body("지금 브랜치에서 이 파일을 바꾼 커밋이 없습니다"),
            Some(Ok(e)) => e.clone(),
        };
        let selected = f.selected;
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
                        div()
                            .id(("fh-row", i))
                            .h(px(44.))
                            .px_3()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(2.))
                            .cursor_pointer()
                            .border_b_1()
                            .border_color(theme::border())
                            .when(sel, |d| d.bg(theme::selection()))
                            .when(!sel, |d| d.hover(|s| s.bg(theme::hover())))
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
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.select_file_history(i, cx)))
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&f.scroll)
        .flex_1();
        let picked = selected.and_then(|i| entries.get(i)).map(|e| e.id);
        let left = div()
            .flex()
            .flex_col()
            .w(px(340.))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(32.))
                    .px_3()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(theme::border())
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(if count >= FILE_LOG_LIMIT { format!("최근 커밋 {count}개") } else { format!("커밋 {count}개") })
                    .when_some(picked, |d, id| {
                        d.child(small_button("fh-goto".into(), "커밋 목록에서 보기", false, cx.listener(move |this, _, _, cx| this.go_to_commit(id, cx))))
                    }),
            )
            .child(scrollbar::with_vertical("fh-sb", list, scrollbar::base(&f.scroll)));
        div().flex().size_full().child(left).child(div().flex_1().min_w_0().h_full().child(f.code.clone())).into_any_element()
    }

    fn render_blame(&self, b: &BlamePanel, cx: &mut Context<Self>) -> AnyElement {
        let blame = match &b.blame {
            None => return message_body("불러오는 중…"),
            Some(Err(e)) => return message_body(e.clone()),
            Some(Ok(bl)) if bl.lines.is_empty() => return message_body("빈 파일입니다"),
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
                        let id = c.map(|c| c.id);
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
                            .when(start, |d| {
                                let (author, when, hex, summary) = c
                                    .map(|c| (c.author.clone(), date::format_list(c.time, now), c.id.to_hex_with_len(7).to_string(), c.summary.clone()))
                                    .unwrap_or_default();
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme::accent()))
                                    .child(div().w(px(56.)).flex_shrink_0().font_family(theme::MONO).child(hex))
                                    .child(div().w(px(84.)).flex_shrink_0().truncate().child(author))
                                    .child(div().flex_1().min_w_0().truncate().child(when))
                                    .tooltip(move |_, cx| text_tooltip(summary.clone(), cx))
                                    .when_some(id, |d, id| d.on_click(cx.listener(move |this, _, _, cx| this.go_to_commit(id, cx))))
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
        .track_scroll(&b.scroll)
        .flex_1();
        let handle = scrollbar::base(&b.scroll);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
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
                    .child("같은 커밋에서 바뀐 줄은 묶어서 한 번만 표시합니다. 왼쪽 칸을 누르면 그 커밋으로 이동합니다."),
            )
            .child(
                scrollbar::with_vertical("blame-sb", list, handle.clone())
                    .child(scrollbar::Scrollbar::horizontal("blame-hsb", handle)),
            )
            .into_any_element()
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

/// Hover label with owned text.
struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().max_w(px(420.)).px_2().py_1().rounded_md().bg(theme::text()).text_xs().text_color(theme::on_accent()).shadow_md().child(self.0.clone())
    }
}

fn text_tooltip(text: impl Into<SharedString>, cx: &mut App) -> gpui::AnyView {
    let text = text.into();
    cx.new(|_| TextTooltip(text)).into()
}
