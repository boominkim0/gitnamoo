//! Repository tab additions for working alongside AI agents (Claude Code,
//! Codex…) that commit, branch and add worktrees from a terminal:
//! - automatic refresh when git data changes outside the app,
//! - the 워크트리(worktree) sidebar section and worktree tab titles,
//! - branch folders (`claude/`, `feat/`) and a branch filter.
//!
//! A child module of `view`, so it works directly on `RepoView`'s fields.

use std::collections::BTreeMap;
use std::path::Path;

use gitnamoo_core::watch::{self, GitPaths, Stamp};
use gitnamoo_core::worktree::{self, Worktree};
use gpui::{Pixels, point};

use super::*;

/// Ask the workspace to open (or switch to) a repository tab.
pub struct OpenRepoTab(pub PathBuf);

impl gpui::EventEmitter<OpenRepoTab> for RepoView {}

/// Seconds between checks of `.git` and of `git status`, for the visible tab
/// of the active window and for everything else.
const STAMP_EVERY: (u32, u32) = (2, 10);
const STATUS_EVERY: (u32, u32) = (5, 30);

pub(super) struct AgentState {
    pub worktrees: Arc<[Worktree]>,
    /// Set when this tab is a linked worktree: the main working tree.
    main_repo: Option<PathBuf>,
    filter: Entity<TextInput>,
    /// The branch search box is shown (opened with the search icon).
    pub filter_open: bool,
    /// Something changed outside while this tab was not being looked at.
    outside_change: bool,
    tab_active: bool,
    window_active: bool,
    paths: Option<GitPaths>,
    stamp: Option<Stamp>,
    status_fp: Option<u64>,
    /// A quiet reload is running.
    reloading: bool,
    /// `on_loaded` is applying a quiet reload: keep the selection and scroll.
    pub quiet: bool,
    /// Check at the next tick regardless of the interval.
    check_now: bool,
    _subs: Vec<Subscription>,
}

impl AgentState {
    pub fn new(window: &mut Window, cx: &mut Context<RepoView>) -> Self {
        let filter = cx.new(|cx| TextInput::new("브랜치·태그·원격·워크트리 찾기", cx));
        let subs = vec![
            cx.observe(&filter, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, cx| {
                this.agents.window_active = window.is_window_active();
                if this.agents.window_active {
                    this.agents.check_now = true;
                }
                cx.notify();
            }),
        ];
        // One timer per tab; each tick decides whether a check is due.
        cx.spawn(async move |this, cx| {
            let mut tick: u32 = 0;
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                tick = tick.wrapping_add(1);
                let Ok(job) = this.update(cx, |this, _| this.watch_job(tick)) else { break };
                let Some((workdir, paths, with_status)) = job else { continue };
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let stamp = Stamp::take(&paths);
                        let fp = if with_status { watch::status_fingerprint(&workdir) } else { None };
                        (stamp, fp)
                    })
                    .await;
                if this.update(cx, |this, cx| this.apply_watch(result.0, result.1, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            worktrees: Arc::from([]),
            main_repo: None,
            filter,
            filter_open: false,
            outside_change: false,
            tab_active: true,
            window_active: window.is_window_active(),
            paths: None,
            stamp: None,
            status_fp: None,
            reloading: false,
            quiet: false,
            check_now: false,
            _subs: subs,
        }
    }
}

impl RepoView {
    // ------------------------------------------------------- outside changes

    /// The workspace tells each tab whether it is the one on screen.
    pub fn set_tab_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.agents.tab_active == active {
            return;
        }
        self.agents.tab_active = active;
        if active {
            self.agents.outside_change = false;
            self.agents.check_now = true;
        }
        cx.notify();
    }

    /// (changed outside since last looked at, number of working-tree changes) for the tab.
    pub fn tab_badge(&self) -> (bool, usize) {
        (self.agents.outside_change, self.changes)
    }

    fn visible(&self) -> bool {
        self.agents.tab_active && self.agents.window_active
    }

    /// What to check this tick: (workdir, git paths, also run `git status`).
    fn watch_job(&mut self, tick: u32) -> Option<(PathBuf, GitPaths, bool)> {
        if !crate::agents_settings::auto_refresh() || self.agents.reloading {
            return None;
        }
        // Don't pull rows out from under the user mid-gesture.
        if self.busy.is_some()
            || !self.multi.is_empty()
            || self.context_menu.is_some()
            || self.name_prompt.is_some()
            || self.drag.is_some()
        {
            return None;
        }
        let workdir = self.repo.as_ref()?.workdir().to_path_buf();
        let paths = self.agents.paths.clone()?;
        let i = usize::from(!self.visible());
        let (stamp_every, status_every) = ([STAMP_EVERY.0, STAMP_EVERY.1][i], [STATUS_EVERY.0, STATUS_EVERY.1][i]);
        let now = std::mem::take(&mut self.agents.check_now);
        if !now && !tick.is_multiple_of(stamp_every) {
            return None;
        }
        Some((workdir, paths, now || tick.is_multiple_of(status_every)))
    }

    fn apply_watch(&mut self, stamp: Stamp, fp: Option<u64>, cx: &mut Context<Self>) {
        let Some(old) = self.agents.stamp else {
            self.agents.stamp = Some(stamp);
            if fp.is_some() {
                self.agents.status_fp = fp;
            }
            return;
        };
        let refs_changed = old.refs != stamp.refs;
        let index_changed = old.index != stamp.index;
        let status_changed = fp.is_some() && self.agents.status_fp.is_some() && fp != self.agents.status_fp;
        self.agents.stamp = Some(stamp);
        if fp.is_some() {
            self.agents.status_fp = fp;
        }
        if !(refs_changed || index_changed || status_changed) {
            return;
        }
        // Index-only changes may be our own `git status` refreshing it: no dot for those.
        if !self.agents.tab_active && (refs_changed || status_changed) {
            self.agents.outside_change = true;
        }
        if refs_changed {
            self.quiet_reload(cx);
        } else {
            self.changes_view.update(cx, |c, cx| c.refresh(cx));
        }
        cx.notify();
    }

    /// Reload history and refs without the busy state, keeping the selected
    /// commit and the scroll position; errors are ignored (a later check retries).
    fn quiet_reload(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        self.agents.reloading = true;
        let keep = self.selected_id();
        let old_row = self.selected;
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { load_repo(path) }).await;
            this.update(cx, |this, cx| {
                this.agents.reloading = false;
                let Ok(loaded) = res else {
                    // Try again at a later check (an empty stamp never matches).
                    this.agents.stamp = Some(Stamp::default());
                    return;
                };
                // An operation started meanwhile: it reloads by itself when done.
                if this.busy.is_some() {
                    return;
                }
                let offset = this.commit_scroll.0.borrow().base_handle.offset();
                this.agents.quiet = true;
                this.on_loaded(Ok(loaded), keep, cx);
                this.agents.quiet = false;
                // New commits above the selection push it down: scroll by as many rows.
                let shift = match (old_row, this.selected) {
                    // At the very top, show the new commits instead.
                    _ if offset.y >= px(0.) => 0.0,
                    (Some(old), Some(new)) if keep.is_some() && this.selected_id() == keep => new as f32 - old as f32,
                    _ => 0.0,
                };
                let y: Pixels = offset.y - px(shift * ROW_H);
                this.commit_scroll.0.borrow().base_handle.set_offset(point(offset.x, y));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After every load: refresh the worktree list and the change baseline.
    pub(super) fn agents_loaded(&mut self, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        cx.spawn(async move |this, cx| {
            let (paths, stamp, fp, worktrees) = cx
                .background_executor()
                .spawn(async move {
                    let paths = watch::resolve(&workdir);
                    let stamp = paths.as_ref().map(Stamp::take);
                    let fp = watch::status_fingerprint(&workdir);
                    let worktrees = worktree::list(&workdir).unwrap_or_default();
                    (paths, stamp, fp, worktrees)
                })
                .await;
            this.update(cx, |this, cx| {
                let workdir = this.repo.as_ref().map(|r| r.workdir().to_path_buf()).unwrap_or_default();
                this.agents.main_repo = worktree::main_of(&worktrees, &workdir);
                this.agents.worktrees = worktrees.into();
                this.agents.paths = paths;
                this.agents.stamp = stamp;
                this.agents.status_fp = fp;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Tab title of a linked worktree: "main repository · branch".
    pub(super) fn worktree_title(&self) -> Option<String> {
        let main = self.agents.main_repo.as_ref()?;
        let repo = main.file_name()?.to_string_lossy().into_owned();
        let branch = self.head_branch.clone().unwrap_or_else(|| "(detached)".into());
        Some(format!("{repo} · {branch}"))
    }

    // --------------------------------------------------------------- worktrees

    fn here(&self) -> PathBuf {
        self.repo.as_ref().map(|r| r.workdir().to_path_buf()).unwrap_or_default()
    }

    /// The other worktree that has `branch` checked out, if any.
    fn branch_holder(&self, branch: &str) -> Option<&Worktree> {
        worktree::holder_of(&self.agents.worktrees, branch, &self.here())
    }

    /// Checking out a branch another worktree holds fails in git: explain instead.
    pub(super) fn guard_worktree_checkout(&mut self, branch: &str, cx: &mut Context<Self>) -> bool {
        let Some(holder) = self.branch_holder(branch) else { return false };
        let where_ = tilde(&holder.path);
        self.problem = Some(Problem {
            op: "브랜치 전환".into(),
            log: format!("'{branch}' is already used by worktree at '{}'", holder.path.display()),
            guide: Guide {
                title: format!("'{branch}'은(는) 다른 워크트리에 체크아웃되어 있습니다"),
                cause: format!(
                    "이 브랜치는 {where_} 워크트리(worktree)에 체크아웃되어 있습니다. Git은 한 브랜치를 두 워크트리에서 동시에 체크아웃할 수 없습니다."
                ),
                steps: vec![
                    "사이드바의 '워크트리' 묶음에서 그 워크트리를 누르면 새 탭으로 열립니다.".into(),
                    "여기서 체크아웃하려면 그 워크트리를 다른 브랜치로 바꾸거나 삭제한 뒤 다시 시도합니다.".into(),
                ],
                fixes: Vec::new(),
                info: false,
            },
            show_log: false,
        });
        cx.notify();
        true
    }

    pub(super) fn worktree_menu_items(&self, ix: usize) -> Vec<(String, MenuCmd, bool)> {
        let Some(w) = self.agents.worktrees.get(ix) else { return Vec::new() };
        let is_here = worktree::canonical(&w.path) == worktree::canonical(&self.here());
        let mut v = Vec::new();
        if !is_here && w.prunable.is_none() {
            v.push(("새 탭으로 열기".to_string(), MenuCmd::OpenWorktree, false));
        }
        if w.prunable.is_none() {
            let reveal = if cfg!(target_os = "macos") { "Finder에서 보기" } else { "탐색기에서 보기" };
            v.push((reveal.to_string(), MenuCmd::RevealWorktree, false));
        }
        v.push(("경로 복사".to_string(), MenuCmd::CopyFullPath, false));
        v.push(("정리 (worktree prune)".to_string(), MenuCmd::PruneWorktrees, false));
        if !w.is_main && !is_here && w.locked.is_none() {
            v.push(("워크트리 삭제…".to_string(), MenuCmd::RemoveWorktree, true));
        }
        v
    }

    pub(super) fn run_worktree_menu(&mut self, ix: usize, cmd: MenuCmd, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.agents.worktrees.get(ix).cloned() else { return };
        match cmd {
            MenuCmd::OpenWorktree => cx.emit(OpenRepoTab(w.path)),
            MenuCmd::RevealWorktree => cx.reveal_path(&w.path),
            MenuCmd::CopyFullPath => self.copy(w.path.display().to_string(), cx),
            MenuCmd::PruneWorktrees => {
                let n = self.agents.worktrees.iter().filter(|w| w.prunable.is_some()).count();
                let msg = if n == 0 {
                    "정리할 워크트리가 없습니다. 그래도 정리할까요?".to_string()
                } else {
                    format!("폴더가 사라진 워크트리 {n}개를 목록에서 지울까요?")
                };
                self.confirm(msg, "폴더가 이미 지워진 worktree의 기록만 지웁니다. 남아 있는 폴더와 파일은 건드리지 않습니다.", "정리", window, cx, |this, cx| {
                    this.run_git("워크트리 정리", worktree::prune, cx)
                });
            }
            MenuCmd::RemoveWorktree => self.remove_worktree(w, window, cx),
            _ => {}
        }
    }

    /// `git worktree remove`; if it has changes, offer to discard them.
    fn remove_worktree(&mut self, w: Worktree, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let msg = format!("워크트리 {}을(를) 삭제할까요?", tilde(&w.path));
        let detail = "폴더가 지워집니다. 브랜치와 커밋은 그대로 남습니다.";
        let answer = window.prompt(PromptLevel::Warning, &msg, Some(detail), &["삭제", "취소"], cx);
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let (wd, p) = (workdir.clone(), w.path.clone());
            let res = cx.background_executor().spawn(async move { worktree::remove(&wd, &p, false) }).await;
            match res {
                Ok(()) => {
                    this.update(cx, |this, cx| {
                        this.message = Some("워크트리 삭제 완료".into());
                        this.reload(cx);
                    })
                    .ok();
                }
                Err(e) if format!("{e:#}").contains("modified or untracked") => {
                    let force = window_handle.update(cx, |_, window, cx| {
                        window.prompt(
                            PromptLevel::Critical,
                            "이 워크트리에 커밋하지 않은 변경이 있습니다.",
                            Some("그래도 삭제하면 커밋하지 않은 변경을 잃습니다."),
                            &["변경 버리고 삭제", "취소"],
                            cx,
                        )
                    });
                    if let Ok(force) = force
                        && force.await == Ok(0)
                    {
                        let path = w.path.clone();
                        this.update(cx, |this, cx| {
                            this.run_git("워크트리 삭제", move |wd| worktree::remove(wd, &path, true), cx)
                        })
                        .ok();
                    }
                }
                Err(e) => {
                    this.update(cx, |this, cx| this.report("워크트리 삭제", format!("{e:#}"), cx)).ok();
                }
            }
        })
        .detach();
    }

    /// The 워크트리(worktree) section; hidden when there is only the main one.
    pub(super) fn render_worktrees(&self, mut list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.agents.worktrees.len() < 2 {
            return list;
        }
        let filtering = !self.agents_filter_empty(cx);
        if filtering && !self.agents.worktrees.iter().any(|w| self.worktree_matches(w, cx)) {
            return list;
        }
        let collapsed = self.collapsed.contains("worktree") && !filtering;
        list = list.child(section_header("worktree", "워크트리", self.agents.worktrees.len(), collapsed, cx));
        if collapsed {
            return list;
        }
        let here = worktree::canonical(&self.here());
        for (i, w) in self.agents.worktrees.iter().enumerate() {
            if !self.worktree_matches(w, cx) {
                continue;
            }
            let is_here = worktree::canonical(&w.path) == here;
            let gone = w.prunable.is_some();
            let title = match (&w.branch, w.bare) {
                (_, true) => "(bare)".to_string(),
                (Some(b), _) => b.clone(),
                (None, _) => format!("(detached {})", w.head.as_deref().map(|h| &h[..h.len().min(7)]).unwrap_or("")),
            };
            let mut tags: Vec<&'static str> = Vec::new();
            if w.is_main {
                tags.push("기본");
            }
            if w.locked.is_some() {
                tags.push("잠김");
            }
            if gone {
                tags.push("정리 대상");
            }
            let path = w.path.clone();
            list = list.child(
                side_row(SharedString::from(format!("worktree-{i}")))
                    .h(px(38.))
                    .when(is_here, |d| d.bg(theme::selection()).text_color(theme::text()))
                    .when(!is_here, |d| d.hover(|s| s.bg(theme::hover())))
                    .when(gone, |d| d.opacity(0.6))
                    .tooltip(move |_, cx| {
                        tooltip(
                            if is_here {
                                "지금 이 탭에서 보고 있는 워크트리입니다"
                            } else if gone {
                                "폴더가 사라진 워크트리입니다"
                            } else {
                                "클릭하면 이 워크트리를 새 탭에서 엽니다"
                            },
                            cx,
                        )
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .child(svg().path(if is_here { icons::CURRENT } else { icons::OPEN_TAB }).size(px(12.)).text_color(
                                if is_here { theme::accent() } else { theme::text_muted() },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .min_w_0()
                                    .child(div().min_w_0().truncate().child(title))
                                    .children(tags.into_iter().map(small_tag)),
                            )
                            .child(div().min_w_0().truncate().text_size(px(11.)).text_color(theme::text_muted()).child(tilde(&w.path))),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_menu(MenuTarget::Worktree(i), ev, cx)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !is_here && !gone {
                            cx.emit(OpenRepoTab(path.clone()));
                        } else if gone {
                            this.message = Some("폴더가 사라진 워크트리입니다. 오른쪽 클릭 메뉴의 정리로 목록에서 지웁니다.".into());
                            cx.notify();
                        }
                    })),
            );
        }
        list
    }

    // ---------------------------------------------------------------- branches

    pub(super) fn render_branch_filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(SIDE_PAD))
            .pt(px(10.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .child(div().flex_1().min_w_0().child(self.agents.filter.clone()))
            .child(row_action(
                "branch-search-close".into(),
                icons::CLOSE,
                "검색 닫기 (Esc)",
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_branch_search(window, cx);
                }),
            ))
    }

    /// The search icon at the top of the sidebar: shows or hides the sidebar filter.
    pub(super) fn branch_search_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        row_action(
            "branch-search".into(),
            icons::SEARCH,
            "사이드바에서 찾기 (브랜치·태그·원격·워크트리·임시저장)",
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if this.agents.filter_open {
                    this.close_branch_search(window, cx);
                } else {
                    this.agents.filter_open = true;
                    this.agents.filter.update(cx, |f, cx| f.focus(window, cx));
                    cx.notify();
                }
            }),
        )
    }

    fn close_branch_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.agents.filter_open = false;
        self.agents.filter.update(cx, |f, cx| f.reset(window, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Esc in the branch search box closes it.
    pub(super) fn close_branch_search_if_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.agents.filter_open || !self.agents.filter.read(cx).is_focused(window) {
            return false;
        }
        self.close_branch_search(window, cx);
        true
    }

    /// True when the sidebar filter is empty or one of `texts` contains it.
    pub(super) fn sidebar_matches(&self, texts: &[&str], cx: &App) -> bool {
        let q = self.filter_query(cx);
        q.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&q))
    }

    /// Rows the sidebar filter leaves, over every section.
    pub(super) fn sidebar_match_count(&self, cx: &App) -> usize {
        let refs = self.refs.iter().filter(|r| matches!(r.kind, RefKind::Local | RefKind::Remote | RefKind::Tag)).filter(|r| self.sidebar_matches(&[&r.name], cx)).count();
        let remotes = self.remote.remotes.iter().filter(|r| self.sidebar_matches(&[&r.name, &r.url], cx)).count();
        let worktrees = if self.agents.worktrees.len() < 2 { 0 } else { self.agents.worktrees.iter().filter(|w| self.worktree_matches(w, cx)).count() };
        let subs = self.hx.submodules.iter().filter(|s| self.sidebar_matches(&[&s.path], cx)).count();
        let stashes = self.stashes.iter().filter(|s| self.sidebar_matches(&[&s.message], cx)).count();
        refs + remotes + worktrees + subs + stashes
    }

    fn worktree_matches(&self, w: &Worktree, cx: &App) -> bool {
        let path = w.path.display().to_string();
        self.sidebar_matches(&[w.branch.as_deref().unwrap_or(""), &path], cx)
    }

    fn filter_query(&self, cx: &App) -> String {
        self.agents.filter.read(cx).text().trim().to_lowercase()
    }

    /// While filtering, folded sections still show their matches.
    pub(super) fn agents_filter_empty(&self, cx: &App) -> bool {
        self.filter_query(cx).is_empty()
    }

    /// Branch/tag rows of one section, `claude/…`-style names folded into folders.
    pub(super) fn render_ref_items(
        &self,
        kind: RefKind,
        items: Vec<&RefLabel>,
        mut list: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let q = self.filter_query(cx);
        let filtering = !q.is_empty();
        let mut folders: BTreeMap<String, Vec<&RefLabel>> = BTreeMap::new();
        let mut plain = Vec::new();
        for r in items.into_iter().filter(|r| !filtering || r.name.to_lowercase().contains(&q)) {
            match folder_of(kind, &r.name) {
                Some(f) => folders.entry(f.to_string()).or_default().push(r),
                None => plain.push(r),
            }
        }
        for (folder, refs) in folders {
            let key = format!("bf:{kind:?}:{folder}");
            // Folders start folded; the stored key marks an opened one.
            let open = filtering || self.collapsed.contains(&key);
            let has_current = kind == RefKind::Local
                && refs.iter().any(|r| self.head_branch.as_deref() == Some(&*r.name));
            let k = key.clone();
            list = list.child(
                side_row(SharedString::from(format!("folder-{key}")))
                    .hover(|s| s.bg(theme::hover()))
                    .child(
                        svg()
                            .path(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT })
                            .size(px(10.))
                            .flex_shrink_0()
                            .mx(px(3.))
                            .text_color(theme::text_dim()),
                    )
                    .child(svg().path(icons::FOLDER).size(px(13.)).flex_shrink_0().text_color(theme::text_muted()))
                    .child(div().min_w_0().truncate().child(format!("{folder}/")))
                    .when(has_current, |d| d.child(svg().path(icons::CURRENT).size(px(10.)).flex_shrink_0().text_color(theme::accent())))
                    .child(div().text_size(px(11.)).text_color(theme::text_dim()).child(refs.len().to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(&k, cx))),
            );
            if open {
                for r in refs {
                    let short = r.name[folder.len() + 1..].to_string();
                    list = list.child(self.ref_row(kind, r, short, true, cx));
                }
            }
        }
        for r in plain {
            list = list.child(self.ref_row(kind, r, r.name.to_string(), false, cx));
        }
        list
    }

    fn ref_row(&self, kind: RefKind, r: &RefLabel, text: String, nested: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let is_current = kind == RefKind::Local && self.head_branch.as_deref() == Some(&*r.name);
        let holder = if kind == RefKind::Local && !is_current { self.branch_holder(&r.name).map(|w| w.path.clone()) } else { None };
        let elsewhere = holder.is_some();
        let label = r.clone();
        let target = r.target;
        side_row(SharedString::from(format!("ref-{kind:?}-{}", r.name)))
            .hover(|s| s.bg(theme::hover()))
            // Rows inside a branch folder hang off a guide line under the folder's chevron.
            .when(nested, |d| d.ml(px(SIDE_PAD + 8.)).pl(px(SIDE_PAD + 2.)).border_l_1().border_color(theme::border()).rounded_l(px(0.)))
            .when(is_current, |d| d.font_weight(FontWeight::MEDIUM).text_color(theme::text()))
            .child(
                div()
                    .w(px(16.))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(
                        svg()
                            .path(match kind {
                                _ if is_current => icons::CURRENT,
                                RefKind::Remote => icons::CLOUD,
                                RefKind::Tag => icons::TAG,
                                _ => icons::BRANCH,
                            })
                            .size(px(12.))
                            .text_color(if is_current { theme::accent() } else { theme::text_dim() }),
                    ),
            )
            .child(div().min_w_0().truncate().child(text))
            .children((kind == RefKind::Local).then(|| self.pr_badge(&r.name)).flatten())
            .when(elsewhere, |d| d.child(small_tag("워크트리")))
            .when_some(holder, |d, path| {
                d.child(div().flex_1()).child(row_action(
                    SharedString::from(format!("ref-open-{}", r.name)),
                    icons::OPEN_TAB,
                    "이 브랜치를 체크아웃한 워크트리를 새 탭에서 엽니다",
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(OpenRepoTab(path.clone()));
                    }),
                ))
            })
            .tooltip(move |_, cx| {
                tooltip(
                    match (kind, elsewhere) {
                        (RefKind::Local, true) => "클릭: 커밋 목록에서 이 브랜치 위치로 이동 (다른 워크트리에서 체크아웃 중)",
                        (RefKind::Local, false) => "클릭: 커밋 목록에서 이 브랜치 위치로 이동 · 더블클릭: 체크아웃",
                        _ => "클릭: 커밋 목록에서 이 위치로 이동 · 더블클릭: 체크아웃",
                    },
                    cx,
                )
            })
            .on_mouse_down(MouseButton::Right, {
                let label = label.clone();
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_menu(MenuTarget::Ref(label.clone()), ev, cx))
            })
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.click_count() >= 2 {
                    this.checkout(&label, cx);
                } else {
                    this.jump_to(target, cx);
                }
            }))
    }
}

/// Load everything a repository tab shows (runs in the background).
pub(super) fn load_repo(path: PathBuf) -> Result<Loaded> {
    let repo = Repo::open(&path)?;
    let refs = repo.refs()?;
    let stashes = cli::stashes(repo.workdir()).unwrap_or_default();
    let stash_refs: Vec<(ObjectId, String)> = stashes.iter().map(|s| (s.id, s.name.clone())).collect();
    let history = repo.load_history(&refs, &stash_refs)?;
    let changes = cli::status_count(repo.workdir()).unwrap_or(0);
    let ahead_behind = cli::ahead_behind(repo.workdir());
    anyhow::Ok(Loaded { repo, refs, history, changes, ahead_behind, stashes })
}

/// The folder a ref is shown in: `claude/fix` → `claude`; remote
/// `origin/feat/x` → `origin/feat` (`origin/main` stays as is).
pub(super) fn folder_of(kind: RefKind, name: &str) -> Option<&str> {
    let skip = usize::from(kind == RefKind::Remote);
    let mut cut = 0;
    for (n, (i, _)) in name.match_indices('/').enumerate() {
        if n == skip {
            cut = i;
            break;
        }
    }
    (cut > 0 && cut + 1 < name.len()).then(|| &name[..cut])
}

/// A small icon button at the right of a sidebar row.
fn row_action(
    id: SharedString,
    icon_path: &'static str,
    tip: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(move |_, cx| tooltip(tip, cx))
        .child(svg().path(icon_path).size(px(12.)).text_color(theme::text_muted()))
        .on_click(on_click)
}

fn small_tag(text: &'static str) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(4.))
        .rounded(px(3.))
        .border_1()
        .border_color(theme::border())
        .text_size(px(10.))
        .text_color(theme::text_muted())
        .child(text)
}

fn tilde(p: &Path) -> String {
    let s = p.display().to_string();
    match crate::dirs::home().map(|h| h.display().to_string()) {
        Some(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_folders() {
        assert_eq!(folder_of(RefKind::Local, "claude/fix-x"), Some("claude"));
        assert_eq!(folder_of(RefKind::Local, "feat/a/b"), Some("feat"));
        assert_eq!(folder_of(RefKind::Local, "main"), None);
        assert_eq!(folder_of(RefKind::Local, "odd/"), None);
        assert_eq!(folder_of(RefKind::Remote, "origin/main"), None);
        assert_eq!(folder_of(RefKind::Remote, "origin/claude/x"), Some("origin/claude"));
        assert_eq!(folder_of(RefKind::Tag, "release/1.0"), Some("release"));
    }
}
