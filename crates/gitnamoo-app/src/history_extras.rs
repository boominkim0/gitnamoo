//! Commits screen extras: the undo toast after history-changing operations,
//! creating and pushing tags, commit signatures and the submodule list.

use std::time::Duration;

use gitnamoo_core::history::{self, SubmoduleState};
use gitnamoo_core::undo::{self, Undo};

use super::*;

/// How long the undo toast stays.
const UNDO_FOR: Duration = Duration::from_secs(10);

/// What to record so an operation can be undone.
pub(crate) enum UndoPlan {
    /// The operation moves HEAD; undo moves it back with this reset mode.
    Head(undo::Mode),
    /// A branch is deleted; undo creates it again at `id`.
    Branch { name: String, id: ObjectId },
}

pub(crate) struct UndoToast {
    seq: u64,
    text: SharedString,
    undo: Undo,
}

pub(crate) struct TagPrompt {
    rev: String,
    name: Entity<TextInput>,
    message: Entity<TextInput>,
    _subs: Vec<Subscription>,
}

impl RepoView {
    // ------------------------------------------------------------------ undo

    /// Like `run_git`, but offers to undo the operation for a few seconds afterwards.
    pub(super) fn run_git_undoable(
        &mut self,
        label: &'static str,
        plan: UndoPlan,
        op: impl FnOnce(&std::path::Path) -> Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        self.busy = Some(format!("{label} 진행 중…").into());
        self.error = None;
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let before = undo::head_state(&workdir).ok();
                    op(&workdir)?;
                    let undo = match plan {
                        UndoPlan::Branch { name, id } => Some(Undo::RestoreBranch { name, id }),
                        UndoPlan::Head(mode) => {
                            let after = undo::head_state(&workdir).ok();
                            before.zip(after).and_then(|(b, a)| Undo::for_head_change(b, a, mode))
                        }
                    };
                    anyhow::Ok(undo)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy = None;
                match res {
                    Ok(undo) => {
                        this.message = Some(format!("{label} 완료").into());
                        if let Some(u) = undo {
                            this.show_undo(format!("{label} 완료"), u, cx);
                        }
                        this.reload(cx);
                    }
                    Err(e) => this.report(label, format!("{e:#}"), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn show_undo(&mut self, text: String, undo: Undo, cx: &mut Context<Self>) {
        self.hx.undo_seq += 1;
        let seq = self.hx.undo_seq;
        self.hx.undo = Some(UndoToast { seq, text: text.into(), undo });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_FOR).await;
            this.update(cx, |this, cx| {
                if this.hx.undo.as_ref().is_some_and(|t| t.seq == seq) {
                    this.hx.undo = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// After a commit from 작업사항: offer to undo it (the changes go back to 준비됨).
    pub(super) fn offer_commit_undo(&mut self, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        cx.spawn(async move |this, cx| {
            let undo = cx
                .background_executor()
                .spawn(async move { undo::last_commit_undo(&workdir) })
                .await;
            if let Some(u) = undo {
                this.update(cx, |this, cx| this.show_undo("커밋 완료".into(), u, cx)).ok();
            }
        })
        .detach();
    }

    fn undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.hx.undo.take() else { return };
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        cx.notify();
        let u = t.undo;
        let keep = matches!(u, Undo::Reset { mode: undo::Mode::Keep, .. });
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let dirty = keep && cx.background_executor().spawn(async move { undo::has_changes(&workdir) }).await;
            if dirty {
                let answer = window_handle.update(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        "작업 중인 변경이 있습니다.",
                        Some("변경은 그대로 두고 실행 취소합니다. 같은 파일이 겹치면 Git이 거부하니, 그때는 먼저 임시저장하세요."),
                        &["실행 취소", "그만두기"],
                        cx,
                    )
                });
                let Ok(answer) = answer else { return };
                if answer.await != Ok(0) {
                    return;
                }
            }
            this.update(cx, |this, cx| this.run_git("실행 취소", move |wd| undo::apply(wd, &u), cx)).ok();
        })
        .detach();
    }

    pub(super) fn render_undo_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.hx.undo.as_ref()?;
        let busy = self.busy.is_some();
        let card = div()
            .id("undo-toast")
            .flex()
            .items_center()
            .gap_3()
            .pl_4()
            .pr_2()
            .py_2()
            .rounded_lg()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .shadow_lg()
            .text_sm()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(t.text.clone())
            .child(
                div()
                    .id("undo-run")
                    .px_3()
                    .py(px(3.))
                    .rounded_md()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::on_accent())
                    .bg(theme::accent())
                    .when(busy, |d| d.opacity(0.5))
                    .when(!busy, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)).on_click(cx.listener(|this, _, window, cx| this.undo_last(window, cx))))
                    .child("실행 취소"),
            )
            .child(
                div()
                    .id("undo-close")
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                    .child("✕")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hx.undo = None;
                        cx.notify();
                    })),
            );
        Some(
            gpui::deferred(div().absolute().left_0().right_0().bottom(px(24.)).flex().justify_center().child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------------ tags

    pub(super) fn open_tag_prompt(&mut self, rev: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| TextInput::new("태그 이름 (예: v1.2.0)", cx));
        let message = cx.new(|cx| TextInput::new("설명 (선택, 적으면 annotated 태그)", cx));
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, _: &EnterPressed, window, cx| this.submit_tag(window, cx)),
            cx.subscribe_in(&message, window, |this, _, _: &EnterPressed, window, cx| this.submit_tag(window, cx)),
        ];
        name.update(cx, |i, cx| i.focus(window, cx));
        self.hx.tag_prompt = Some(TagPrompt { rev, name, message, _subs: subs });
        cx.notify();
    }

    fn submit_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.hx.tag_prompt else { return };
        let name = p.name.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let message = p.message.read(cx).text().trim().to_string();
        let rev = p.rev.clone();
        self.hx.tag_prompt = None;
        window.focus(&self.focus, cx);
        self.run_git("태그 만들기", move |wd| history::create_tag(wd, &name, &rev, Some(&message)), cx);
    }

    pub(super) fn push_tag(&mut self, tag: String, cx: &mut Context<Self>) {
        self.run_git("태그 올리기", move |wd| history::push_tag(wd, &tag).map(|_| ()), cx);
    }

    pub(super) fn render_tag_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.hx.tag_prompt.as_ref()?;
        let dialog = div()
            .id("tag-dialog")
            .w(px(400.))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().font_weight(FontWeight::MEDIUM).child("태그 만들기"))
            .child(div().text_xs().text_color(theme::text_muted()).child(format!("커밋: {}", &p.rev[..p.rev.len().min(10)])))
            .child(p.name.clone())
            .child(p.message.clone())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_normal()
                    .child("설명을 비우면 이름만 있는 태그(lightweight)를 만듭니다. 만든 태그는 사이드바 태그 메뉴에서 올릴 수 있습니다."),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(small_button("tag-cancel".into(), "취소", false, cx.listener(|this, _, window, cx| {
                        this.hx.tag_prompt = None;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    })))
                    .child(
                        div()
                            .id("tag-ok")
                            .px_3()
                            .py(px(2.))
                            .rounded_sm()
                            .text_xs()
                            .text_color(theme::on_accent())
                            .bg(theme::accent())
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .child("만들기")
                            .on_click(cx.listener(|this, _, window, cx| this.submit_tag(window, cx))),
                    ),
            );
        Some(
            gpui::deferred(div().absolute().inset_0().flex().justify_center().pt(px(120.)).bg(theme::overlay_strong()).child(dialog))
                .with_priority(2)
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ signature

    pub(super) fn load_signature(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        self.hx.signature = None;
        cx.spawn(async move |this, cx| {
            let sig = cx.background_executor().spawn(async move { history::signature(&workdir, id) }).await;
            if let Ok(Some(s)) = sig {
                this.update(cx, |this, cx| {
                    if this.detail.as_ref().is_some_and(|d| d.id == id) {
                        this.hx.signature = Some((id, s));
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    /// The 서명 row value for the inspector, when the commit is signed.
    pub(super) fn signature_label(&self, id: ObjectId) -> Option<(&'static str, gpui::Rgba)> {
        let (sid, s) = self.hx.signature?;
        if sid != id {
            return None;
        }
        let color = match s {
            history::Signature::Verified => theme::accent(),
            history::Signature::Bad => theme::danger(),
            history::Signature::Unverified => theme::text_muted(),
        };
        Some((s.label(), color))
    }

    // ----------------------------------------------------------- submodules

    pub(super) fn load_submodules(&mut self, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        cx.spawn(async move |this, cx| {
            let subs = cx.background_executor().spawn(async move { history::submodules(&workdir).unwrap_or_default() }).await;
            this.update(cx, |this, cx| {
                this.hx.submodules = subs.into();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Sidebar section listing submodules (only when there are any).
    pub(super) fn render_submodules(&self, mut list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.hx.submodules.is_empty() {
            return list;
        }
        let collapsed = self.collapsed.contains("submodule");
        list = list.child(section_header("submodule", "서브모듈", self.hx.submodules.len(), collapsed, cx));
        if collapsed {
            return list;
        }
        for (i, s) in self.hx.submodules.iter().enumerate() {
            let note = match s.state {
                SubmoduleState::UpToDate => None,
                SubmoduleState::NotInitialized => Some("받지 않음"),
                SubmoduleState::Changed => Some("커밋 다름"),
                SubmoduleState::Conflict => Some("충돌"),
            };
            let path = s.path.clone();
            list = list.child(
                side_row(SharedString::from(format!("submodule-{i}")))
                    .hover(|s| s.bg(theme::hover()))
                    .child(icon(icons::FOLDER, theme::text_muted()))
                    .child(div().flex_1().min_w_0().truncate().child(s.path.clone()))
                    .child(div().flex_shrink_0().font_family(theme::MONO).text_xs().text_color(theme::text_dim()).child(s.commit.chars().take(7).collect::<String>()))
                    .when_some(note, |d, n| d.child(div().flex_shrink_0().text_xs().text_color(theme::warn_fg()).child(n)))
                    .on_click(cx.listener(move |this, _, _, cx| this.copy(path.clone(), cx))),
            );
        }
        list.child(
            side_row("submodule-update".into())
                .hover(|s| s.bg(theme::hover()))
                .text_color(theme::text_muted())
                .child(icon(icons::FETCH, theme::text_muted()))
                .child(div().min_w_0().truncate().child("서브모듈 갱신"))
                .on_click(cx.listener(|this, _, _, cx| this.run_git("서브모듈 갱신", history::update_submodules, cx))),
        )
    }
}
