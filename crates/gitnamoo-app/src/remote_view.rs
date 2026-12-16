//! Remote and network features of the repository view: progress and cancel for
//! fetch/pull/push, picking the push remote, safe force push, the remote list
//! in the sidebar, and GitHub pull requests through the `gh` CLI.
//!
//! A child module of `view`, so it can extend `RepoView` directly.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use gitnamoo_core::progress::{self, Progress, Watch};
use gitnamoo_core::remote::{self, PullMode, PushTarget, Remote};

use super::*;

/// How long an open-PR list stays fresh before `gh` is asked again.
const PR_REFRESH: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct RemoteState {
    net: Option<NetOp>,
    remotes: Vec<Remote>,
    /// `gh` is installed and a remote is on github.com.
    gh: bool,
    /// Open PRs by head branch; `None` = unknown (not asked yet or `gh` failed).
    prs: Option<HashMap<String, u32>>,
    prs_checked: Option<Instant>,
    /// Branch of the last push, for "강제로 올리기" in the guide.
    last_push: Option<String>,
    choose: Option<ChooseRemote>,
    prompt: Option<RemotePrompt>,
}

/// A running network operation.
struct NetOp {
    label: &'static str,
    percent: Option<u8>,
    cancel: Arc<AtomicBool>,
}

/// "어느 원격에 올릴까요?" dialog.
struct ChooseRemote {
    branch: String,
    force: bool,
    remotes: Vec<String>,
}

enum PromptAction {
    Add,
    Rename { old: String },
    SetUrl { name: String },
}

struct RemotePrompt {
    action: PromptAction,
    name: Option<Entity<TextInput>>,
    url: Option<Entity<TextInput>>,
    _subs: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoteCmd {
    // On a local branch.
    ForcePush,
    PrCreate,
    PrView,
    // On a remote.
    CopyUrl,
    EditUrl,
    Rename,
    Add,
    Remove,
}

impl RepoView {
    // ------------------------------------------------------------ running

    /// Like `run_git`, but for network operations: shows progress in the
    /// toolbar and can be cancelled.
    pub(super) fn run_net(
        &mut self,
        label: &'static str,
        op: impl FnOnce(&std::path::Path, &Watch) -> Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let cancel: Arc<AtomicBool> = Arc::default();
        let (tx, mut rx) = futures_channel::mpsc::unbounded::<Progress>();
        let watch = Watch {
            cancel: cancel.clone(),
            idle: progress::DEFAULT_IDLE,
            on_progress: Box::new(move |p| {
                let _ = tx.unbounded_send(p);
            }),
        };
        self.busy = Some(format!("{label} 진행 중…").into());
        self.remote.net = Some(NetOp { label, percent: None, cancel });
        self.error = None;
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let task = cx.background_executor().spawn(async move { op(&workdir, &watch) });
            // The channel closes when the operation (and its `watch`) is done.
            while let Some(p) = rx.next().await {
                this.update(cx, |this, cx| {
                    if let Some(n) = this.remote.net.as_mut() {
                        n.percent = Some(p.percent);
                    }
                    cx.notify();
                })
                .ok();
            }
            let res = task.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.remote.net = None;
                match res {
                    Ok(()) => {
                        this.message = Some(format!("{label} 완료").into());
                        // A push may have opened or updated a PR.
                        this.remote.prs_checked = None;
                        this.reload(cx);
                    }
                    Err(e) if progress::is_cancelled(&e) => {
                        this.message = Some(format!("{label}을(를) 취소했습니다").into());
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

    pub(super) fn net_fetch(&mut self, cx: &mut Context<Self>) {
        self.run_net("최신화", remote::fetch_all, cx);
    }

    pub(super) fn net_pull(&mut self, mode: PullMode, cx: &mut Context<Self>) {
        self.run_net("받기", move |wd, w| remote::pull(wd, mode, w), cx);
    }

    /// Toolbar 올리기: `git push` of the current branch.
    pub(super) fn net_push(&mut self, cx: &mut Context<Self>) {
        self.remote.last_push = self.head_branch.clone();
        self.run_net("올리기", remote::push_current, cx);
    }

    pub(super) fn net_pull_then_push(&mut self, cx: &mut Context<Self>) {
        self.run_net("올리기", |wd, w| remote::pull(wd, PullMode::Rebase, w).and_then(|_| remote::push_current(wd, w)), cx);
    }

    pub(super) fn net_delete_remote_branch(&mut self, name: String, cx: &mut Context<Self>) {
        self.run_net("원격 브랜치 삭제", move |wd, w| remote::delete_remote_branch(wd, &name, w), cx);
    }

    /// Push `branch` to the right remote: its upstream's, the only one, or
    /// the one the user picks. `force` asks for confirmation first.
    pub(super) fn push_branch_to_remote(&mut self, branch: String, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        match remote::push_target(&workdir, &branch) {
            Ok(PushTarget::Remote(r)) => self.confirm_push(branch, r, force, window, cx),
            Ok(PushTarget::Choose(remotes)) => {
                self.remote.choose = Some(ChooseRemote { branch, force, remotes });
                cx.notify();
            }
            Ok(PushTarget::None) => self.report("올리기", "원격 저장소가 없습니다".into(), cx),
            Err(e) => self.report("올리기", format!("{e:#}"), cx),
        }
    }

    fn confirm_push(&mut self, branch: String, remote_name: String, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !force {
            self.start_push(branch, remote_name, false, cx);
            return;
        }
        let msg = format!("'{branch}'을(를) '{remote_name}'에 강제로 올릴까요?");
        self.confirm(
            msg,
            "원격 브랜치의 기록을 내 브랜치로 덮어씁니다(--force-with-lease). 마지막 최신화 뒤 다른 사람이 올린 커밋이 있으면 Git이 멈추므로 그 커밋은 지워지지 않습니다.",
            "강제로 올리기",
            window,
            cx,
            move |this, cx| this.start_push(branch, remote_name, true, cx),
        );
    }

    fn start_push(&mut self, branch: String, remote_name: String, force: bool, cx: &mut Context<Self>) {
        self.remote.last_push = Some(branch.clone());
        let label = if force { "강제로 올리기" } else { "올리기" };
        self.run_net(label, move |wd, w| remote::push_branch(wd, &branch, &remote_name, force, w), cx);
    }

    /// The guide's "강제로 올리기(안전)" button.
    pub(super) fn force_push_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(branch) = self.remote.last_push.clone().or_else(|| self.head_branch.clone()) {
            self.push_branch_to_remote(branch, true, window, cx);
        }
    }

    fn cancel_net(&mut self, cx: &mut Context<Self>) {
        if let Some(n) = &self.remote.net {
            n.cancel.store(true, Ordering::Relaxed);
            self.busy = Some(format!("{} 취소하는 중…", n.label).into());
            cx.notify();
        }
    }

    // ------------------------------------------------------ remotes & PRs

    /// Reload the remote list and, when stale, the open PRs (after each load).
    pub(super) fn refresh_remotes(&mut self, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let ask_prs = self.remote.prs_checked.is_none_or(|t| t.elapsed() >= PR_REFRESH);
        if ask_prs {
            self.remote.prs_checked = Some(Instant::now());
        }
        cx.spawn(async move |this, cx| {
            let (remotes, gh, prs) = cx
                .background_executor()
                .spawn(async move {
                    let remotes = remote::list(&workdir).unwrap_or_default();
                    let gh = remote::gh_program().is_some() && remotes.iter().any(Remote::is_github);
                    let prs = (gh && ask_prs).then(|| remote::pr_list(&workdir).ok());
                    (remotes, gh, prs)
                })
                .await;
            this.update(cx, |this, cx| {
                this.remote.remotes = remotes;
                this.remote.gh = gh;
                if let Some(prs) = prs {
                    this.remote.prs = prs;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pr_of(&self, branch: &str) -> Option<u32> {
        self.remote.prs.as_ref()?.get(branch).copied()
    }

    /// Extra entries for a local branch's context menu.
    pub(super) fn remote_branch_menu(&self, branch: &str) -> Vec<(String, MenuCmd, bool)> {
        let mut v = vec![(format!("'{branch}' 강제로 올리기(안전)…"), MenuCmd::Remote(RemoteCmd::ForcePush), false)];
        if self.remote.gh {
            match (self.remote.prs.is_some(), self.pr_of(branch)) {
                (_, Some(n)) => v.push((format!("PR #{n} 보기"), MenuCmd::Remote(RemoteCmd::PrView), false)),
                (true, None) => v.push(("PR 만들기".to_string(), MenuCmd::Remote(RemoteCmd::PrCreate), false)),
                (false, None) => {
                    v.push(("PR 만들기".to_string(), MenuCmd::Remote(RemoteCmd::PrCreate), false));
                    v.push(("PR 보기".to_string(), MenuCmd::Remote(RemoteCmd::PrView), false));
                }
            }
        }
        v
    }

    /// Context menu of a remote in the sidebar.
    pub(super) fn remote_menu_items(&self) -> Vec<(String, MenuCmd, bool)> {
        vec![
            ("주소 복사".to_string(), MenuCmd::Remote(RemoteCmd::CopyUrl), false),
            ("주소 바꾸기…".to_string(), MenuCmd::Remote(RemoteCmd::EditUrl), false),
            ("이름 바꾸기…".to_string(), MenuCmd::Remote(RemoteCmd::Rename), false),
            ("원격 추가…".to_string(), MenuCmd::Remote(RemoteCmd::Add), false),
            ("원격 삭제…".to_string(), MenuCmd::Remote(RemoteCmd::Remove), true),
        ]
    }

    /// Run a remote command. `name` is the branch (branch commands) or the
    /// remote (remote commands).
    pub(super) fn run_remote_cmd(&mut self, cmd: RemoteCmd, name: String, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            RemoteCmd::ForcePush => self.push_branch_to_remote(name, true, window, cx),
            RemoteCmd::PrCreate => self.run_gh("PR 만들기", move |wd| remote::pr_create_web(wd, &name), cx),
            RemoteCmd::PrView => self.run_gh("PR 보기", move |wd| remote::pr_view_web(wd, &name), cx),
            RemoteCmd::CopyUrl => {
                if let Some(r) = self.remote.remotes.iter().find(|r| r.name == name) {
                    self.copy(r.url.clone(), cx);
                }
            }
            RemoteCmd::EditUrl => {
                let url = self.remote.remotes.iter().find(|r| r.name == name).map(|r| r.url.clone()).unwrap_or_default();
                self.open_remote_prompt(PromptAction::SetUrl { name }, "", &url, window, cx);
            }
            RemoteCmd::Rename => self.open_remote_prompt(PromptAction::Rename { old: name.clone() }, &name, "", window, cx),
            RemoteCmd::Add => self.open_remote_prompt(PromptAction::Add, "", "", window, cx),
            RemoteCmd::Remove => {
                let msg = format!("원격 '{name}'을(를) 삭제할까요?");
                self.confirm(
                    msg,
                    "이 저장소에서 원격 연결과 원격 브랜치 목록만 지웁니다. 원격 서버의 저장소는 그대로 남습니다.",
                    "삭제",
                    window,
                    cx,
                    move |this, cx| this.run_git("원격 삭제", move |wd| remote::remove(wd, &name), cx),
                );
            }
        }
    }

    /// Run a `gh` command that opens the browser.
    fn run_gh(&mut self, label: &'static str, op: impl FnOnce(&std::path::Path) -> Result<()> + Send + 'static, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        self.message = Some("브라우저에서 GitHub 페이지를 엽니다".into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { op(&workdir) }).await;
            if let Err(e) = res {
                this.update(cx, |this, cx| this.report(label, format!("{e:#}"), cx)).ok();
            }
        })
        .detach();
    }

    fn open_remote_prompt(&mut self, action: PromptAction, name: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let make = |placeholder: &str, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            let input = cx.new(|cx| TextInput::new(placeholder.to_string(), cx));
            if !text.is_empty() {
                let text = text.to_string();
                input.update(cx, |i, cx| {
                    use gpui::EntityInputHandler;
                    i.replace_text_in_range(None, &text, window, cx)
                });
            }
            input
        };
        let name_input = (!matches!(action, PromptAction::SetUrl { .. })).then(|| make("원격 이름 (예: origin)", name, window, cx));
        let url_input = (!matches!(action, PromptAction::Rename { .. })).then(|| make("주소 (예: https://github.com/팀/저장소.git)", url, window, cx));
        let mut subs = Vec::new();
        for input in name_input.iter().chain(url_input.iter()) {
            subs.push(cx.subscribe_in(input, window, |this, _, _: &EnterPressed, window, cx| this.submit_remote_prompt(window, cx)));
        }
        if let Some(first) = name_input.as_ref().or(url_input.as_ref()) {
            first.update(cx, |i, cx| i.focus(window, cx));
        }
        self.remote.prompt = Some(RemotePrompt { action, name: name_input, url: url_input, _subs: subs });
        cx.notify();
    }

    fn submit_remote_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.remote.prompt.take() else { return };
        let name = p.name.as_ref().map(|i| i.read(cx).text().trim().to_string()).unwrap_or_default();
        let url = p.url.as_ref().map(|i| i.read(cx).text().trim().to_string()).unwrap_or_default();
        window.focus(&self.focus, cx);
        match p.action {
            PromptAction::Add => self.run_git("원격 추가", move |wd| remote::add(wd, &name, &url), cx),
            PromptAction::Rename { old } if !name.is_empty() && name != old => {
                self.run_git("원격 이름 바꾸기", move |wd| remote::rename(wd, &old, &name), cx)
            }
            PromptAction::SetUrl { name } if !url.is_empty() => {
                self.run_git("원격 주소 바꾸기", move |wd| remote::set_url(wd, &name, &url), cx)
            }
            _ => {}
        }
        cx.notify();
    }

    // ---------------------------------------------------------- rendering

    /// Toolbar status while a network operation runs: "올리기 45%" + 취소.
    pub(super) fn render_net_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.remote.net.as_ref()?;
        let cancelling = n.cancel.load(Ordering::Relaxed);
        let text = match (cancelling, n.percent) {
            (true, _) => format!("{} 취소하는 중…", n.label),
            (false, Some(p)) => format!("{} {p}%", n.label),
            (false, None) => format!("{} 진행 중…", n.label),
        };
        let bar = div()
            .w(px(80.))
            .h(px(4.))
            .flex_shrink_0()
            .rounded_full()
            .bg(theme::border())
            .child(div().h_full().rounded_full().bg(theme::accent()).w(px(80. * f32::from(n.percent.unwrap_or(0)) / 100.)));
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_color(theme::text_muted())
                .child(text)
                .when(n.percent.is_some() && !cancelling, |d| d.child(bar))
                .when(!cancelling, |d| {
                    d.child(small_button("net-cancel".into(), "취소", false, cx.listener(|this, _, _, cx| this.cancel_net(cx))))
                })
                .into_any_element(),
        )
    }

    /// "PR #n" next to a branch in the sidebar.
    pub(super) fn pr_badge(&self, branch: &str) -> Option<AnyElement> {
        let n = self.pr_of(branch)?;
        Some(
            div()
                .ml_auto()
                .flex_shrink_0()
                .px(px(5.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme::border())
                .text_size(px(10.))
                .text_color(theme::text_muted())
                .child(format!("PR #{n}"))
                .into_any_element(),
        )
    }

    /// "원격 저장소" section of the sidebar: name and URL of each remote.
    pub(super) fn render_remotes_section(&self, mut list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.repo.is_none() {
            return list;
        }
        let collapsed = self.collapsed.contains("remotes");
        list = list.child(section_header("remotes", "원격 저장소", self.remote.remotes.len(), collapsed, cx));
        if collapsed {
            return list;
        }
        for (i, r) in self.remote.remotes.iter().enumerate() {
            let name = r.name.clone();
            list = list.child(
                side_row(SharedString::from(format!("remote-repo-{i}")))
                    .h(px(36.))
                    .hover(|s| s.bg(theme::hover()))
                    .child(icon(icons::CLOUD, theme::text_muted()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().truncate().child(r.name.clone()))
                            .child(div().truncate().text_size(px(11.)).text_color(theme::text_muted()).child(r.url.clone())),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_menu(MenuTarget::Remote(name.clone()), ev, cx)),
                    ),
            );
        }
        list.child(
            side_row("remote-add".into())
                .text_color(theme::text_muted())
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .child(div().w(px(16.)).flex_shrink_0().flex().justify_center().child("+"))
                .child("원격 추가…")
                .on_click(cx.listener(|this, _, window, cx| this.run_remote_cmd(RemoteCmd::Add, String::new(), window, cx))),
        )
    }

    /// Remote picker and remote add/rename dialogs.
    pub(super) fn render_remote_overlays(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = if let Some(c) = &self.remote.choose {
            let mut buttons = div().flex().flex_col().gap_1();
            for (i, r) in c.remotes.iter().enumerate() {
                let url = self.remote.remotes.iter().find(|x| &x.name == r).map(|x| x.url.clone()).unwrap_or_default();
                let (branch, remote_name, force) = (c.branch.clone(), r.clone(), c.force);
                buttons = buttons.child(
                    div()
                        .id(("choose-remote", i))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(6.))
                        .rounded_md()
                        .border_1()
                        .border_color(theme::border())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .child(icon(icons::CLOUD, theme::accent()))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(div().font_weight(FontWeight::MEDIUM).child(r.clone()))
                                .child(div().truncate().text_xs().text_color(theme::text_muted()).child(url)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.remote.choose = None;
                            this.confirm_push(branch.clone(), remote_name.clone(), force, window, cx);
                        })),
                );
            }
            div()
                .child(div().font_weight(FontWeight::MEDIUM).child(format!("'{}'을(를) 어느 원격에 올릴까요?", c.branch)))
                .child(div().text_xs().text_color(theme::text_muted()).child("이 브랜치는 아직 연결된 원격 브랜치가 없습니다. 고른 원격에 같은 이름으로 만들고 연결합니다."))
                .child(buttons)
                .child(div().flex().justify_end().child(small_button("choose-cancel".into(), "취소", false, cx.listener(|this, _, _, cx| {
                    this.remote.choose = None;
                    cx.notify();
                }))))
        } else if let Some(p) = &self.remote.prompt {
            let title = match &p.action {
                PromptAction::Add => "원격 추가".to_string(),
                PromptAction::Rename { old } => format!("원격 '{old}' 이름 바꾸기"),
                PromptAction::SetUrl { name } => format!("원격 '{name}' 주소 바꾸기"),
            };
            div()
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .children(p.name.clone().map(|i| div().flex().flex_col().gap_1().child(div().text_xs().text_color(theme::text_muted()).child("이름")).child(i)))
                .children(p.url.clone().map(|i| div().flex().flex_col().gap_1().child(div().text_xs().text_color(theme::text_muted()).child("주소")).child(i)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(small_button("remote-prompt-cancel".into(), "취소", false, cx.listener(|this, _, window, cx| {
                            this.remote.prompt = None;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        })))
                        .child(
                            div()
                                .id("remote-prompt-ok")
                                .px_3()
                                .py(px(2.))
                                .rounded_sm()
                                .text_xs()
                                .text_color(theme::on_accent())
                                .bg(theme::accent())
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .child("확인")
                                .on_click(cx.listener(|this, _, window, cx| this.submit_remote_prompt(window, cx))),
                        ),
                )
        } else {
            return None;
        };
        let card = dialog
            .id("remote-dialog")
            .w(px(420.))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(
            gpui::deferred(div().absolute().inset_0().flex().justify_center().pt(px(120.)).bg(theme::overlay_strong()).child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }
}
