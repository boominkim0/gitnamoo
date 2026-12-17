//! Main repository window: toolbar, sidebar, commit graph, commit detail and diff.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Focusable, FontWeight, InteractiveElement,
    CursorStyle, Entity, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    ClipboardItem, PromptLevel, Render, Subscription, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, prelude::*, px,
    Div, Stateful, img, svg,
    uniform_list,
};
use gitnamoo_core::cli::{self, DiffLine, FileChange, LineKind, StashEntry};
use gitnamoo_core::guide::{self, Fix, Guide};
use gitnamoo_core::{CommitDetail, History, ObjectId, RefKind, RefLabel, Repo, date};

use crate::graph_paint;
use crate::{help_content, help_view, tour_view};
use crate::theme;
use crate::notices;
use crate::modal;
use crate::recent;
use crate::avatars;
use crate::icons;
use crate::changes::{ChangesEvent, ChangesView, small_button};
use crate::code_view::{CodeSpec, CodeView, OpenInTab};
use crate::filetree::{self, Row, RowKind};
use crate::scrollbar;
use crate::selection::{Doc, SelectHost, Selection};
use crate::input::{EnterPressed, TextInput};
use crate::terminal_panel::TerminalPanel;
use crate::{CopyText, ToggleTerminal, Fetch, Pull, Push, Refresh, SelectNext, SelectPrev, ShowChanges, ShowCommits, Stash, ToggleSidebar};

#[path = "remote_view.rs"]
mod remote_view;
#[path = "agents_view.rs"]
mod agents_view;
pub use agents_view::OpenRepoTab;
#[path = "history_search.rs"]
pub(crate) mod history_search;
#[path = "history_panels.rs"]
mod history_panels;
#[path = "history_extras.rs"]
mod history_extras;
#[path = "history_rebase.rs"]
mod history_rebase;

use history_extras::UndoPlan;
use history_search::HistoryState;
use gitnamoo_core::undo::Mode as UndoMode;

const ROW_H: f32 = 24.0;
pub(crate) const DIFF_ROW_H: f32 = 18.0;

struct Loaded {
    repo: Repo,
    refs: Vec<RefLabel>,
    history: History,
    changes: usize,
    ahead_behind: Option<(u32, u32)>,
    stashes: Vec<StashEntry>,
}

/// Widths (px) of the commit list columns; the description column takes the rest.

/// Selection document of the branch name in the toolbar.
const HEADER_DOC: Doc = Doc::Info(5000);
#[derive(Clone, Copy)]
struct Columns {
    /// `None` = fit the graph (capped) until the user drags it.
    graph: Option<f32>,
    author: f32,
    date: f32,
    sha: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Col {
    Graph,
    Author,
    Date,
    Sha,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Info,
    Code,
}

/// An in-progress mouse drag.
#[derive(Clone, Copy)]
enum Drag {
    Column { col: Col, start_x: f32, start_w: f32 },
    Inspector { start_y: f32, start_h: f32 },
    CodeFiles { start_x: f32, start_w: f32 },
    Sidebar { start_x: f32, start_w: f32 },
    /// Left edge of the terminal panel: dragging left widens it.
    Terminal { start_x: f32, start_w: f32 },
}

const MIN_INSPECTOR_H: f32 = 140.0;

/// What a sidebar context menu was opened on.
#[derive(Clone)]
enum MenuTarget {
    Ref(RefLabel),
    Stash(usize),
    /// One or more commit rows (several when right-clicking a multi-selection).
    Commits(Vec<usize>),
    /// A file or folder in the code inspector, as a repository-relative path.
    Path(String),
    /// A remote (by name) in the sidebar's 원격 저장소 section.
    Remote(String),
    /// An entry of the 워크트리(worktree) section.
    Worktree(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuCmd {
    Show,
    Checkout,
    CheckoutDetached,
    NewBranch,
    Rename,
    Merge,
    Rebase,
    Push,
    CopyName,
    Delete,
    DeleteRemote,
    StashApply,
    StashPop,
    StashDrop,
    CherryPick,
    Revert,
    ResetMixed,
    ResetHard,
    CopyIds,
    CopyShortIds,
    CopyMessages,
    CopyPath,
    CopyFullPath,
    /// Remote / GitHub commands (`remote_view.rs`).
    Remote(remote_view::RemoteCmd),
    OpenWorktree,
    RevealWorktree,
    RemoveWorktree,
    PruneWorktrees,
    CreateTag,
    PushTag,
    CleanupFromHere,
    FileHistory,
    Blame,
}

struct ContextMenu {
    pos: gpui::Point<gpui::Pixels>,
    target: MenuTarget,
}

enum NameAction {
    NewBranch { start: String },
    Rename { old: String },
    /// Keeps the `On <branch>: ` prefix git puts on stash messages.
    RenameStash { entry: StashEntry, prefix: String },
}

/// Small modal asking for a branch name.
struct NamePrompt {
    title: String,
    action: NameAction,
    input: Entity<TextInput>,
    /// For a new branch: switch to it after creating.
    checkout: bool,
    _sub: Subscription,
}

/// A failed operation with guidance, shown in a dismissible panel.
struct Problem {
    op: String,
    log: String,
    guide: Guide,
    show_log: bool,
}

/// What the main area shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Changes,
    Commits,
    /// Index into `stashes`.
    Stash(usize),
}

pub struct RepoView {
    focus: FocusHandle,
    path: Option<PathBuf>,
    repo: Option<Repo>,
    refs: Arc<[RefLabel]>,
    history: Option<Arc<History>>,
    /// (colour, lane) of HEAD's graph row: the trunk. Computed once per history,
    /// because looking up one row replays the lane layout from a checkpoint.
    trunk: Option<(u8, u16)>,
    head_branch: Option<String>,
    changes: usize,
    /// Commits ahead of / behind the upstream branch.
    ahead_behind: Option<(u32, u32)>,
    stashes: Arc<[StashEntry]>,

    mode: Mode,
    cols: Columns,
    inspector_h: f32,
    inspector_tab: InspectorTab,
    /// Collapsed sidebar sections ("local", "remote", "tag", "stash").
    collapsed: HashSet<String>,
    drag: Option<Drag>,
    sidebar_visible: bool,
    selection: Selection,
    /// Width of the file list in the inspector's 코드 tab.
    code_files_w: f32,
    sidebar_w: f32,
    sidebar_scroll: gpui::ScrollHandle,
    info_scroll: gpui::ScrollHandle,
    multi_scroll: gpui::ScrollHandle,
    terminal: Option<Entity<TerminalPanel>>,
    context_menu: Option<ContextMenu>,
    problem: Option<Problem>,
    /// File viewer in the inspector's 코드 tab.
    code_view: Entity<CodeView>,
    /// The commit inspector can be closed; selecting a commit opens it again.
    inspector_open: bool,
    /// Rows picked with ⌘/⌃/⇧-click; when 2+ the inspector shows batch actions.
    multi: Vec<usize>,
    /// Start row for ⇧-click ranges.
    anchor: Option<usize>,
    name_prompt: Option<NamePrompt>,
    terminal_open: bool,
    terminal_w: f32,
    /// Collapsed folders in the inspector's file tree.
    code_collapsed: HashSet<String>,
    changes_view: Entity<ChangesView>,
    /// Remotes, network progress and PRs (`remote_view.rs`).
    remote: remote_view::RemoteState,
    /// Auto refresh, worktrees, branch folders (agents_view.rs).
    agents: agents_view::AgentState,
    /// Commits-screen features: search, file history, blame, undo, tags…
    hx: HistoryState,
    _subscriptions: Vec<Subscription>,

    selected: Option<usize>,
    detail: Option<CommitDetail>,
    files: Arc<[FileChange]>,
    selected_file: Option<usize>,
    /// Bumped on every selection so late background results are discarded.
    generation: u64,

    busy: Option<SharedString>,
    message: Option<SharedString>,
    error: Option<SharedString>,

    commit_scroll: UniformListScrollHandle,
    file_scroll: UniformListScrollHandle,
}

impl RepoView {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let changes_view = cx.new(|cx| ChangesView::new(window, cx));
        let code_view = cx.new(|cx| CodeView::new(false, cx));
        let subscriptions = vec![
            // "새 탭에서 보기" in the code viewer: the workspace opens the tab.
            cx.subscribe(&code_view, |_, _, ev: &OpenInTab, cx| cx.emit(OpenInTab(ev.0.clone(), ev.1))),
            cx.subscribe(&changes_view, |this, _, ev: &ChangesEvent, cx| match ev {
                ChangesEvent::Count(n) => {
                    this.changes = *n;
                    cx.notify();
                }
                ChangesEvent::Problem { op, log } => {
                    this.report(op, log.clone(), cx);
                }
                ChangesEvent::Committed => {
                    this.message = Some("커밋 완료".into());
                    this.offer_commit_undo(cx);
                    this.reload(cx);
                }
                ChangesEvent::HistoryChanged(msg) => {
                    this.message = Some(msg.clone());
                    this.reload(cx);
                }
            }),
            // Files may have changed in an editor while the window was in the background.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.repo.is_some() {
                    this.changes_view.update(cx, |c, cx| c.refresh(cx));
                }
            }),
        ];
        let layout = recent::load_layout();
        let diff_scroll = UniformListScrollHandle::new();
        let num = |k: &str, d: f32| layout.get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
        let cols = Columns {
            graph: layout.get("graph").and_then(|v| v.parse().ok()),
            author: num("author", 150.0),
            date: num("date", 130.0),
            sha: num("sha", 72.0),
        };
        let collapsed: HashSet<String> = layout
            .get("collapsed")
            .map(|v| v.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_else(|| ["tag".to_string()].into_iter().collect());
        let inspector_tab = if layout.get("inspector_tab").map(String::as_str) == Some("code") {
            InspectorTab::Code
        } else {
            InspectorTab::Info
        };
        // Keep relative dates ("3분 전") current.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.mode == Mode::Commits {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            focus,
            cols,
            inspector_h: num("inspector_h", 320.0),
            inspector_tab,
            collapsed,
            drag: None,
            sidebar_visible: layout.get("sidebar").map(String::as_str) != Some("hidden"),
            selection: Selection::new(diff_scroll.clone(), DIFF_ROW_H),
            code_files_w: num("code_files", 320.0),
            sidebar_w: num("sidebar_w", 230.0),
            sidebar_scroll: gpui::ScrollHandle::new(),
            info_scroll: gpui::ScrollHandle::new(),
            multi_scroll: gpui::ScrollHandle::new(),
            terminal: None,
            context_menu: None,
            problem: None,
            code_view,
            // Starts closed; clicking a commit opens it.
            inspector_open: false,
            multi: Vec::new(),
            anchor: None,
            name_prompt: None,
            terminal_open: false,
            terminal_w: num("terminal_w", 520.0),
            code_collapsed: HashSet::new(),
            path: None,
            repo: None,
            refs: Arc::from([]),
            history: None,
            trunk: None,
            head_branch: None,
            changes: 0,
            ahead_behind: None,
            stashes: Arc::from([]),
            mode: Mode::Commits,
            changes_view,
            remote: Default::default(),
            agents: agents_view::AgentState::new(window, cx),
            hx: HistoryState::default(),
            _subscriptions: subscriptions,
            selected: None,
            detail: None,
            files: Arc::from([]),
            selected_file: None,
            generation: 0,
            busy: None,
            message: None,
            error: None,
            commit_scroll: UniformListScrollHandle::new(),
            file_scroll: UniformListScrollHandle::new(),
        };
        if let Some(p) = path {
            this.open(p, cx);
        }
        this
    }

    // ---------------------------------------------------------------- loading

    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let keep = self.selected_id();
        let same_repo = self.path.as_ref() == Some(&path);
        self.path = Some(path.clone());
        self.busy = Some("불러오는 중…".into());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { agents_view::load_repo(path) }).await;
            this.update(cx, |this, cx| this.on_loaded(res, if same_repo { keep } else { None }, cx))
                .ok();
        })
        .detach();
    }

    fn on_loaded(&mut self, res: Result<Loaded>, keep: Option<ObjectId>, cx: &mut Context<Self>) {
        self.busy = None;
        match res {
            Ok(l) => {
                self.head_branch = l.repo.head_branch();
                recent::remember(l.repo.workdir());
                self.changes = l.changes;
                self.ahead_behind = l.ahead_behind;
                self.stashes = l.stashes.into();
                if let Mode::Stash(i) = self.mode
                    && i >= self.stashes.len()
                {
                    self.mode = Mode::Commits;
                }
                let workdir = l.repo.workdir().to_path_buf();
                self.changes_view.update(cx, |c, cx| c.set_workdir(workdir, cx));
                self.refs = l.refs.into();
                let history = Arc::new(l.history);
                let kept = keep.and_then(|id| history.row_of(&id));
                let sel = kept
                    .or(history.head_row)
                    .map(|r| r as usize)
                    .or(if history.is_empty() { None } else { Some(0) });
                self.trunk = history
                    .head_row
                    .and_then(|h| history.graph_rows(h as usize..h as usize + 1).first().map(|r| (r.color, r.lane)));
                self.history = Some(history);
                self.repo = Some(l.repo);
                self.refresh_remotes(cx);
                self.history_reloaded(cx);
                // Restore the selection without switching screens or jumping:
                // a reload only scrolls if the kept commit went out of view.
                self.selected = sel;
                if let Some(ix) = sel {
                    let id = self.history.as_ref().map(|h| h.ids[ix]).unwrap();
                    // An automatic refresh leaves the shown commit and the scroll alone.
                    let unchanged = self.agents.quiet && self.detail.as_ref().is_some_and(|d| d.id == id);
                    if self.mode == Mode::Commits && !unchanged {
                        self.show_commit(id, cx);
                    }
                    if !self.agents.quiet {
                        let strategy = if kept.is_some() { ScrollStrategy::Nearest } else { ScrollStrategy::Center };
                        self.commit_scroll.scroll_to_item(ix, strategy);
                    }
                }
                self.agents_loaded(cx);
            }
            Err(e) => {
                self.error = Some(format!("{e:#}").into());
                self.repo = None;
                self.history = None;
                self.trunk = None;
            }
        }
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.path.clone() {
            self.open(p, cx);
        }
    }

    /// Text for this repository's tab.
    pub fn tab_title(&self) -> String {
        if let Some(t) = self.worktree_title() {
            return t;
        }
        if let Some(r) = &self.repo {
            return r.name();
        }
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "저장소".into())
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn selected_id(&self) -> Option<ObjectId> {
        Some(self.history.as_ref()?.ids[self.selected?])
    }

    // -------------------------------------------------------------- selection

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(history) = &self.history else { return };
        if ix >= history.len() {
            return;
        }
        if self.selected == Some(ix) && self.mode == Mode::Commits {
            if !self.inspector_open || !self.multi.is_empty() {
                self.inspector_open = true;
                self.multi.clear();
                self.anchor = Some(ix);
                cx.notify();
            }
            return;
        }
        let id = history.ids[ix];
        self.selected = Some(ix);
        self.anchor = Some(ix);
        self.multi.clear();
        self.mode = Mode::Commits;
        self.inspector_open = true;
        self.show_commit(id, cx);
    }

    fn select_stash(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(s) = self.stashes.get(ix) else { return };
        let id = s.id;
        self.mode = Mode::Stash(ix);
        self.show_commit(id, cx);
    }

    /// Load message, changed files and first diff of a commit into the detail pane.
    fn show_commit(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        self.selection.clear();
        let Some(repo) = &self.repo else { return };
        self.generation += 1;
        let generation = self.generation;
        self.detail = repo.detail(id).ok();
        self.files = Arc::from([]);
        self.selected_file = None;
        self.code_view.update(cx, |v, cx| v.set_spec(None, cx));
        cx.notify();

        let first_parent = self.detail.as_ref().and_then(|d| d.parents.first().copied());
        let workdir = repo.workdir().to_path_buf();
        self.load_signature(id, cx);
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { cli::commit_files(&workdir, id, first_parent) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match files {
                    Ok(f) => {
                        this.files = f.into();
                        if !this.files.is_empty() {
                            this.select_file(0, cx);
                        }
                    }
                    Err(e) => this.error = Some(format!("{e:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select_file(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selection.clear();
        let (Some(repo), Some(detail)) = (&self.repo, &self.detail) else { return };
        let Some(file) = self.files.get(ix).cloned() else { return };
        self.selected_file = Some(ix);
        let spec = CodeSpec {
            workdir: repo.workdir().to_path_buf(),
            commit: detail.id,
            parent: detail.parents.first().copied(),
            file,
        };
        self.code_view.update(cx, |v, cx| v.set_spec(Some(spec), cx));
        cx.notify();
    }

    fn jump_to(&mut self, target: ObjectId, cx: &mut Context<Self>) {
        let Some(row) = self.history.as_ref().and_then(|h| h.row_of(&target)) else { return };
        self.mode = Mode::Commits;
        self.selected = None;
        self.select(row as usize, cx);
        self.commit_scroll.scroll_to_item(row as usize, ScrollStrategy::Center);
    }

    /// Commit row click: plain selects; ⌘/⌃ toggles a row; ⇧ selects a range.
    fn click_commit(&mut self, ix: usize, ev: &ClickEvent, cx: &mut Context<Self>) {
        let m = ev.modifiers();
        if ev.click_count() >= 2 && !(m.platform || m.control || m.shift) {
            self.select(ix, cx);
            self.checkout_row(ix, cx);
            return;
        }
        if (m.platform || m.control) && self.selected.is_some() {
            if self.multi.is_empty() {
                self.multi = self.selected.into_iter().collect();
            }
            match self.multi.iter().position(|&r| r == ix) {
                Some(p) => {
                    self.multi.remove(p);
                }
                None => self.multi.push(ix),
            }
            self.multi.sort_unstable();
            self.anchor = Some(ix);
            if self.multi.len() <= 1 {
                let only = self.multi.first().copied().unwrap_or(ix);
                self.multi.clear();
                self.selected = None;
                self.select(only, cx);
                return;
            }
            self.inspector_open = true;
            cx.notify();
        } else if m.shift && self.anchor.is_some() {
            let a = self.anchor.unwrap();
            self.multi = (a.min(ix)..=a.max(ix)).collect();
            if self.multi.len() <= 1 {
                self.multi.clear();
                self.select(ix, cx);
                return;
            }
            self.inspector_open = true;
            cx.notify();
        } else {
            self.select(ix, cx);
        }
    }

    fn row_ids(&self, rows: &[usize]) -> Vec<String> {
        let Some(h) = &self.history else { return Vec::new() };
        rows.iter().filter_map(|&r| h.ids.get(r)).map(|id| id.to_string()).collect()
    }

    /// Double-click: switch to a local branch on this commit if there is one
    /// (avoids a detached HEAD), otherwise check out the commit itself.
    /// A stash row opens the stash instead.
    fn checkout_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(h) = self.history.clone() else { return };
        let labels = h.labels.get(&(ix as u32)).cloned().unwrap_or_default();
        if let Some(st) = labels.iter().find(|l| l.kind == RefKind::Stash) {
            if let Some(i) = self.stashes.iter().position(|s| *s.name == *st.name) {
                self.select_stash(i, cx);
            }
            return;
        }
        let local = labels
            .iter()
            .filter(|l| l.kind == RefKind::Local)
            .find(|l| self.head_branch.as_deref() != Some(&*l.name))
            .or_else(|| labels.iter().find(|l| l.kind == RefKind::Local));
        match local {
            Some(l) if self.head_branch.as_deref() == Some(&*l.name) => {
                self.message = Some(format!("이미 '{}' 브랜치입니다", l.name).into());
                cx.notify();
            }
            Some(l) => {
                let l = l.clone();
                self.checkout(&l, cx);
            }
            None => {
                let id = h.ids[ix].to_string();
                self.run_git("체크아웃", move |wd| cli::checkout_detached(wd, &id), cx);
            }
        }
    }

    /// Run a batch commit action. Rows are newest-first (lower row = newer).
    fn commit_action(&mut self, rows: Vec<usize>, cmd: MenuCmd, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = rows;
        rows.sort_unstable();
        rows.retain(|&r| self.history.as_ref().is_some_and(|h| !h.is_stash(r)));
        if rows.is_empty() {
            return;
        }
        let newest_first = self.row_ids(&rows);
        let mut oldest_first = newest_first.clone();
        oldest_first.reverse();
        let n = rows.len();
        let summaries: Vec<String> = {
            let repo = self.repo.as_mut();
            match (repo, &self.history) {
                (Some(repo), Some(h)) => rows.iter().map(|&r| repo.summary(h.ids[r]).map(|s| s.summary.to_string()).unwrap_or_default()).collect(),
                _ => Vec::new(),
            }
        };
        match cmd {
            MenuCmd::CherryPick => self.run_sequencer("체리픽", move |wd| cli::cherry_pick(wd, &oldest_first), window, cx),
            MenuCmd::CreateTag => self.open_tag_prompt(newest_first[0].clone(), window, cx),
            MenuCmd::CleanupFromHere => self.open_rebase(rows[0], window, cx),
            MenuCmd::Revert => {
                let msg = if n == 1 { "이 커밋을 되돌리는 새 커밋을 만들까요?".to_string() } else { format!("커밋 {n}개를 되돌리는 새 커밋들을 만들까요?") };
                self.confirm(msg, "최신 커밋부터 하나씩 되돌림 커밋이 만들어집니다.", "되돌리기", window, cx, move |this, cx| {
                    let ids = newest_first.clone();
                    this.run_git_undoable("되돌리기", UndoPlan::Head(UndoMode::Keep), move |wd| cli::revert(wd, &ids), cx)
                });
            }
            MenuCmd::ResetMixed | MenuCmd::ResetHard => {
                let target = newest_first[0].clone();
                let cur = self.head_branch.clone().unwrap_or_else(|| "HEAD".into());
                let hard = cmd == MenuCmd::ResetHard;
                let msg = format!("'{cur}'을(를) {}(으)로 리셋할까요?", &target[..7]);
                let detail = if hard {
                    "이 커밋 이후의 커밋과 작업 중인 모든 변경 사항이 사라집니다. 되돌리기 어렵습니다."
                } else {
                    "이 커밋 이후의 커밋은 브랜치에서 빠지고, 그 변경 내용은 작업 폴더에 남습니다."
                };
                self.confirm(msg, detail, if hard { "모두 버리고 리셋" } else { "리셋" }, window, cx, move |this, cx| {
                    let mode = if hard { cli::ResetMode::Hard } else { cli::ResetMode::Mixed };
                    let undo = UndoPlan::Head(if hard { UndoMode::Keep } else { UndoMode::Mixed });
                    this.run_git_undoable("리셋", undo, move |wd| cli::reset(wd, &target, mode), cx)
                });
            }
            MenuCmd::CopyIds => self.copy(newest_first.join("\n"), cx),
            MenuCmd::CopyShortIds => self.copy(newest_first.iter().map(|i| &i[..7]).collect::<Vec<_>>().join(" "), cx),
            MenuCmd::CopyMessages => self.copy(summaries.join("\n"), cx),
            MenuCmd::Checkout => {
                let id = newest_first[0].clone();
                self.run_git("체크아웃", move |wd| cli::checkout_detached(wd, &id), cx)
            }
            MenuCmd::NewBranch => {
                self.open_name_prompt("새 브랜치", NameAction::NewBranch { start: newest_first[0].clone() }, "", window, cx)
            }
            _ => {}
        }
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.message = Some("복사했습니다".into());
        cx.notify();
    }

    /// Cherry-pick/revert: on a conflict, offer to abort so the repo isn't left half-done.
    fn run_sequencer(
        &mut self,
        label: &'static str,
        op: impl FnOnce(&std::path::Path) -> Result<()> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        self.busy = Some(format!("{label} 진행 중…").into());
        cx.notify();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let wd = workdir.clone();
            let (res, undo) = cx
                .background_executor()
                .spawn(async move {
                    let before = gitnamoo_core::undo::head_state(&wd).ok();
                    let res = op(&wd);
                    let after = gitnamoo_core::undo::head_state(&wd).ok();
                    let undo = before.zip(after).and_then(|(b, a)| gitnamoo_core::undo::Undo::for_head_change(b, a, UndoMode::Keep));
                    let undo = undo.filter(|_| res.is_ok());
                    (res, undo)
                })
                .await;
            let failed = res.as_ref().err().map(|e| format!("{e:#}"));
            this.update(cx, |this, cx| {
                this.busy = None;
                if let Some(u) = undo {
                    this.show_undo(format!("{label} 완료"), u, cx);
                }
                match &failed {
                    None => this.message = Some(format!("{label} 완료").into()),
                    Some(e) => this.error = Some(e.clone().into()),
                }
                this.reload(cx);
            })
            .ok();
            let Some(err) = failed else { return };
            let answer = window_handle.update(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    &format!("{label} 중 충돌이 생겼습니다."),
                    Some(&format!("작업사항 화면 맨 위의 충돌 목록에서 해결한 뒤 \"계속하기\"를 누르면 이어집니다.\n\n{err}")),
                    &["작업사항에서 해결하기", &format!("{label} 취소")],
                    cx,
                )
            });
            let Ok(answer) = answer else { return };
            let answer = answer.await;
            if answer == Ok(0) {
                window_handle
                    .update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.show_changes(&ShowChanges, window, cx)).ok();
                    })
                    .ok();
            } else if answer == Ok(1) {
                let res = cx.background_executor().spawn(async move { cli::abort_sequencer(&workdir) }).await;
                this.update(cx, |this, cx| {
                    match res {
                        Ok(()) => {
                            this.error = None;
                            this.message = Some(format!("{label}를 취소했습니다").into());
                        }
                        Err(e) => this.error = Some(format!("{e:#}").into()),
                    }
                    this.reload(cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Commits || self.step_filtered(false, cx) {
            return;
        }
        if let Some(ix) = self.selected.filter(|i| *i > 0) {
            self.select(ix - 1, cx);
            self.commit_scroll.scroll_to_item(ix - 1, ScrollStrategy::Top);
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Commits || self.step_filtered(true, cx) {
            return;
        }
        let len = self.history.as_ref().map_or(0, |h| h.len());
        let next = self.selected.map_or(0, |i| i + 1);
        if next < len {
            self.select(next, cx);
            self.commit_scroll.scroll_to_item(next, ScrollStrategy::Top);
        }
    }

    // ---------------------------------------------------------------- actions

    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    fn fetch(&mut self, _: &Fetch, _: &mut Window, cx: &mut Context<Self>) {
        self.net_fetch(cx);
    }

    fn pull(&mut self, _: &Pull, _: &mut Window, cx: &mut Context<Self>) {
        self.net_pull(gitnamoo_core::remote::PullMode::FastForward, cx);
    }

    fn stash(&mut self, _: &Stash, _: &mut Window, cx: &mut Context<Self>) {
        self.run_git("임시저장", cli::stash, cx);
    }

    fn show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::Changes;
        self.changes_view.update(cx, |c, cx| c.refresh(cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Switch to a screen for the manual ("이 화면 열기") or a tour step.
    pub fn show_screen(&mut self, screen: help_content::Screen, window: &mut Window, cx: &mut Context<Self>) {
        match screen {
            help_content::Screen::Changes => self.show_changes(&ShowChanges, window, cx),
            help_content::Screen::Commits => self.show_commits(&ShowCommits, window, cx),
            help_content::Screen::Terminal if !self.terminal_open => self.toggle_terminal(&ToggleTerminal, window, cx),
            _ => {}
        }
    }

    fn show_commits(&mut self, _: &ShowCommits, _: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::Commits;
        if let Some(ix) = self.selected {
            let id = self.history.as_ref().map(|h| h.ids[ix]);
            if let Some(id) = id {
                self.show_commit(id, cx);
            }
        }
        cx.notify();
    }

    fn stash_op(&mut self, ix: usize, op: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.stashes.get(ix) else { return };
        let name = s.name.clone();
        match op {
            "apply" => self.run_git("임시저장 적용", move |wd| cli::stash_apply(wd, &name), cx),
            "pop" => self.run_git("임시저장 꺼내기", move |wd| cli::stash_pop(wd, &name), cx),
            _ => {
                // Dropping a stash cannot be undone from the UI: confirm first.
                let answer = window.prompt(
                    PromptLevel::Warning,
                    &format!("{name}을(를) 삭제할까요?"),
                    Some("삭제한 임시저장은 되돌릴 수 없습니다."),
                    &["삭제", "취소"],
                    cx,
                );
                cx.spawn(async move |this, cx| {
                    if answer.await == Ok(0) {
                        this.update(cx, |this, cx| {
                            this.run_git("임시저장 삭제", move |wd| cli::stash_drop(wd, &name), cx)
                        })
                        .ok();
                    }
                })
                .detach();
            }
        }
    }

    fn push(&mut self, _: &Push, _: &mut Window, cx: &mut Context<Self>) {
        self.net_push(cx);
    }

    fn checkout(&mut self, label: &RefLabel, cx: &mut Context<Self>) {
        let name = label.name.to_string();
        if label.kind == RefKind::Local && self.guard_worktree_checkout(&name, cx) {
            return;
        }
        match label.kind {
            RefKind::Local => self.run_git("브랜치 전환", move |wd| cli::switch_branch(wd, &name), cx),
            RefKind::Remote => {
                self.run_git("원격 브랜치 체크아웃", move |wd| cli::switch_remote_branch(wd, &name), cx)
            }
            _ => {}
        }
    }

    fn run_git(
        &mut self,
        label: &'static str,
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
            let res = cx.background_executor().spawn(async move { op(&workdir) }).await;
            this.update(cx, |this, cx| {
                this.busy = None;
                match res {
                    Ok(()) => {
                        this.message = Some(format!("{label} 완료").into());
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

    /// Show guidance for a failed operation (informational results become a message).
    fn report(&mut self, op: &str, log: String, cx: &mut Context<Self>) {
        let g = guide::explain(op, &log);
        if g.info {
            self.error = None;
            self.message = Some(g.title.into());
        } else {
            self.error = Some(g.title.clone().into());
            self.problem = Some(Problem { op: op.to_string(), log, guide: g, show_log: false });
        }
        cx.notify();
    }

    fn run_fix(&mut self, fix: Fix, window: &mut Window, cx: &mut Context<Self>) {
        let op = self.problem.take().map(|p| p.op).unwrap_or_default();
        self.error = None;
        match fix {
            Fix::Retry => match op.as_str() {
                "최신화" => self.net_fetch(cx),
                "받기" => self.net_pull(gitnamoo_core::remote::PullMode::FastForward, cx),
                "올리기" => self.net_push(cx),
                "임시저장" => self.run_git("임시저장", cli::stash, cx),
                _ => self.reload(cx),
            },
            Fix::PullRebase => self.net_pull(gitnamoo_core::remote::PullMode::Rebase, cx),
            Fix::PullMerge => self.net_pull(gitnamoo_core::remote::PullMode::Merge, cx),
            Fix::StashAndPull => self.run_git("받기", cli::stash_and_pull, cx),
            Fix::StashOnly => self.run_git("임시저장", cli::stash, cx),
            Fix::PushSetUpstream => match self.head_branch.clone() {
                Some(branch) => self.push_branch_to_remote(branch, false, window, cx),
                None => self.run_git("올리기", cli::push_set_upstream, cx),
            },
            Fix::PullThenPush => self.net_pull_then_push(cx),
            Fix::ForcePush => self.force_push_last(window, cx),
            Fix::MergeAbort => self.run_git("병합 취소", cli::merge_abort, cx),
            Fix::RebaseAbort => self.run_git("리베이스 취소", cli::rebase_abort, cx),
            Fix::SequencerAbort => self.run_git("취소", cli::abort_sequencer, cx),
            Fix::RemoveLock => {
                self.confirm(
                    "잠금 파일(.git/index.lock)을 지울까요?".into(),
                    "다른 프로그램에서 Git 작업이 실행 중이 아닐 때만 지우세요.",
                    "지우기",
                    window,
                    cx,
                    |this, cx| this.run_git("잠금 해제", cli::remove_index_lock, cx),
                );
            }
            Fix::ShowChanges => self.show_changes(&ShowChanges, window, cx),
            Fix::OpenTerminal => {
                if !self.terminal_open {
                    self.toggle_terminal(&ToggleTerminal, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn render_problem(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.problem.as_ref()?;
        let g = &p.guide;
        let mut steps = div().flex().flex_col().gap_1();
        for (i, step) in g.steps.iter().enumerate() {
            steps = steps.child(
                div()
                    .flex()
                    .gap_2()
                    .text_sm()
                    .child(div().w(px(16.)).flex_shrink_0().text_color(theme::text_muted()).child(format!("{}.", i + 1)))
                    .child(div().flex_1().min_w_0().whitespace_normal().child(step.clone())),
            );
        }
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (i, fix) in g.fixes.iter().copied().enumerate() {
            let primary = i == 0;
            buttons = buttons.child(
                div()
                    .id(("fix", i))
                    .px_3()
                    .py(px(5.))
                    .rounded_md()
                    .text_sm()
                    .border_1()
                    .cursor_pointer()
                    .when(primary, |d| d.bg(theme::accent()).border_color(theme::accent()).text_color(theme::on_accent()))
                    .when(!primary, |d| d.bg(theme::bg()).border_color(theme::border()))
                    .hover(|s| s.opacity(0.85))
                    .child(fix.label())
                    .on_click(cx.listener(move |this, _, window, cx| this.run_fix(fix, window, cx))),
            );
        }
        let log = p.log.clone();
        let show_log = p.show_log;
        let topic = help_content::topic_for_guide(g);
        let link = |id: &'static str, label: &'static str| {
            div().id(id).cursor_pointer().text_xs().text_color(theme::text_muted()).hover(|s| s.text_color(theme::text())).child(label)
        };
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().text_color(theme::text_soft()).whitespace_normal().child(g.cause.clone()))
            .when(!g.steps.is_empty(), |d| {
                d.child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::text_muted()).child("이렇게 해보세요")).child(steps)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(link("toggle-log", if show_log { "▾ Git 로그 숨기기" } else { "▸ Git 로그 보기" }).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(p) = this.problem.as_mut() {
                            p.show_log = !p.show_log;
                        }
                        cx.notify();
                    })))
                    .child(link("copy-log", "로그 복사").on_click(cx.listener(move |this, _, _, cx| this.copy(log.clone(), cx))))
                    .child(link("problem-help", "자세히 보기").on_click(move |_, window, cx| help_view::request(topic, window, cx))),
            )
            .when(show_log, |d| {
                d.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(theme::sidebar_bg())
                        .border_1()
                        .border_color(theme::border())
                        .font_family(theme::MONO)
                        .text_xs()
                        .whitespace_normal()
                        .child(self.selectable(Doc::Info(3000), 0, p.log.clone(), cx)),
                )
            });
        let title = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .size(px(20.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(theme::warn_bg())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(theme::warn_fg())
                    .child("!"),
            )
            .child(div().min_w_0().whitespace_normal().child(g.title.clone()));
        let mut m = modal::Modal::dialog("problem", title, 520., body, self.modal_close(cx, |this, _, cx| {
            this.problem = None;
            cx.notify();
        }));
        if !g.fixes.is_empty() {
            m = m.footer(buttons);
        }
        Some(m.render())
    }

    /// A modal's close callback that runs `f` on this view.
    pub(super) fn modal_close(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> modal::OnClose {
        let view = cx.entity().downgrade();
        std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| f(this, window, cx)).ok();
        })
    }

    /// Esc: close the dialog on top, if any. Returns false when none is open.
    pub(super) fn close_top_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.problem.take().is_some() {
        } else if self.name_prompt.take().is_some() {
        } else if self.hx.tag_prompt.take().is_some() {
        } else if self.close_remote_dialog() {
        } else {
            return false;
        }
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    // --------------------------------------------------------------- rendering

    /// Messages and errors set by operations become toasts (and entries in the bell list).
    fn flush_notices(&mut self, cx: &mut Context<Self>) {
        let mut out = Vec::new();
        if let Some(e) = self.error.take() {
            out.push((notices::Kind::Error, e));
        }
        if let Some(m) = self.message.take() {
            out.push((notices::Kind::Info, m));
        }
        if out.is_empty() {
            return;
        }
        let source: Option<SharedString> = self.repo.as_ref().and_then(|r| r.workdir().file_name()).map(|n| n.to_string_lossy().into_owned().into());
        cx.defer(move |cx| {
            for (kind, text) in out {
                notices::push(kind, text, source.clone(), cx);
            }
        });
    }

    /// Toasts that belong to this tab (progress of a running operation, undo), for the
    /// workspace's toast stack at the top centre.
    pub fn render_tab_toasts(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(net) = self.render_net_status(cx) {
            out.push(notices::card("toast-progress").pr_3().child(net).into_any_element());
        } else if let Some(b) = &self.busy {
            out.push(notices::card("toast-progress").pr_3().text_color(theme::text_muted()).child(b.clone()).into_any_element());
        }
        out.extend(self.render_undo_toast(cx));
        out
    }

    /// The checked-out branch, or `HEAD (abc1234)` when detached.
    fn branch_label(&self) -> String {
        match (&self.head_branch, self.history.as_ref().and_then(|h| h.head_row)) {
            (Some(b), _) => b.clone(),
            (None, Some(row)) => {
                let id = self.history.as_ref().map(|h| h.ids[row as usize]).unwrap();
                format!("HEAD ({})", id.to_hex_with_len(7))
            }
            (None, None) => "—".into(),
        }
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (ahead, behind) = self.ahead_behind.unwrap_or((0, 0));
        let busy = self.busy.is_some();
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(44.))
            .px_3()
            .bg(theme::toolbar_bg())
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .id("toggle-sidebar")
                    .w(px(28.))
                    .h(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(self.sidebar_visible, |d| d.bg(theme::selection()))
                    .hover(|s| s.bg(theme::hover()))
                    .child(icon(icons::SIDEBAR, if self.sidebar_visible { theme::accent() } else { theme::text() }))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_sidebar(&ToggleSidebar, w, cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .pr_3()
                    .mr_2()
                    .border_r_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .p(px(2.))
                            .rounded_md()
                            .bg(theme::sidebar_bg())
                            .border_1()
                            .border_color(theme::border())
                            .child(mode_tab(
                                "mode-changes",
                                icons::CHANGES,
                                "작업사항",
                                (self.changes > 0).then_some(self.changes),
                                self.mode == Mode::Changes,
                                if cfg!(target_os = "macos") { "작업사항 (⌘1)" } else { "작업사항 (Ctrl+1)" },
                                cx.listener(|this, _, w, cx| this.show_changes(&ShowChanges, w, cx)),
                            ))
                            .child(mode_tab(
                                "mode-commits",
                                icons::COMMITS,
                                "커밋들",
                                None,
                                self.mode == Mode::Commits,
                                if cfg!(target_os = "macos") { "커밋들 (⌘2)" } else { "커밋들 (Ctrl+2)" },
                                cx.listener(|this, _, w, cx| this.show_commits(&ShowCommits, w, cx)),
                            ))
                            .child(tour_view::anchor("nav")),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(toolbar_button("fetch", icons::FETCH, "최신화", "Fetch", None, busy, cx.listener(|this, _, w, cx| this.fetch(&Fetch, w, cx))))
                    .child(toolbar_button("pull", icons::PULL, "받기", "Pull", (behind > 0).then_some(behind), busy, cx.listener(|this, _, w, cx| this.pull(&Pull, w, cx))))
                    .child(toolbar_button("push", icons::PUSH, "올리기", "Push", (ahead > 0).then_some(ahead), busy, cx.listener(|this, _, w, cx| this.push(&Push, w, cx))))
                    .child(toolbar_button("stash", icons::STASH, "임시저장", "Stash", None, busy, cx.listener(|this, _, w, cx| this.stash(&Stash, w, cx))))
                    .child(tour_view::anchor("sync-buttons")),
            )
            .child(div().flex_1())
            .child({
                let open = self.reflog_open();
                div()
                    .id("toggle-reflog")
                    .relative()
                    .h(px(30.))
                    .px_2()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(open, |d| d.bg(theme::selection()))
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(|_, cx| tooltip("작업 기록 (Reflog)", cx))
                    .child(icon(icons::LIST, if open { theme::accent() } else { theme::text() }))
                    .child(tour_view::anchor("history-tools"))
                    .on_click(cx.listener(|this, _, w, cx| this.show_reflog(&history_search::ShowReflog, w, cx)))
            })
            .child(
                div()
                    .id("toggle-terminal")
                    .relative()
                    .ml_1()
                    .h(px(30.))
                    .px_2p5()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .when(self.terminal_open, |d| d.bg(theme::selection()))
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(|_, cx| tooltip(if cfg!(target_os = "macos") { "터미널 (⌘J)" } else { "터미널 (Ctrl+J)" }, cx))
                    .child(icon(icons::TERMINAL, if self.terminal_open { theme::accent() } else { theme::text() }))
                    .child(tour_view::anchor("terminal-button"))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_terminal(&ToggleTerminal, w, cx))),
            )
    }

    // ------------------------------------------------------------------ layout

    fn graph_width(&self) -> f32 {
        self.cols.graph.unwrap_or_else(|| {
            let lanes = self.history.as_ref().map_or(1, |h| h.max_lanes);
            f32::from(graph_paint::width_for(lanes))
        })
    }

    fn save_layout(&self) {
        let mut collapsed: Vec<&str> = self.collapsed.iter().map(String::as_str).collect();
        collapsed.sort();
        let mut v = vec![
            ("author", self.cols.author.to_string()),
            ("date", self.cols.date.to_string()),
            ("sha", self.cols.sha.to_string()),
            ("inspector_h", self.inspector_h.to_string()),
            ("inspector_tab", if self.inspector_tab == InspectorTab::Code { "code" } else { "info" }.to_string()),
            ("collapsed", collapsed.join(",")),
            ("code_files", self.code_files_w.to_string()),
            ("sidebar_w", self.sidebar_w.to_string()),
            ("terminal_w", self.terminal_w.to_string()),
            ("sidebar", if self.sidebar_visible { "shown" } else { "hidden" }.to_string()),
        ];
        if let Some(g) = self.cols.graph {
            v.push(("graph", g.to_string()));
        }
        recent::save_layout(&v);
    }

    // ------------------------------------------------------- context menus

    fn open_menu(&mut self, target: MenuTarget, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.context_menu = Some(ContextMenu { pos: ev.position, target });
        cx.notify();
    }

    /// Menu entries for a target: (label, command, destructive).
    fn menu_items(&self, target: &MenuTarget) -> Vec<(String, MenuCmd, bool)> {
        let cur = self.head_branch.clone().unwrap_or_else(|| "HEAD".into());
        match target {
            MenuTarget::Ref(r) => {
                let n = &r.name;
                match r.kind {
                    RefKind::Local => {
                        let is_current = self.head_branch.as_deref() == Some(&**n);
                        let mut v = vec![("커밋 보기".to_string(), MenuCmd::Show, false)];
                        if !is_current {
                            v.push((format!("'{n}' 체크아웃"), MenuCmd::Checkout, false));
                        }
                        v.push((format!("'{n}'에서 새 브랜치…"), MenuCmd::NewBranch, false));
                        v.push(("이름 바꾸기…".to_string(), MenuCmd::Rename, false));
                        if !is_current {
                            v.push((format!("'{n}'을(를) '{cur}'에 병합"), MenuCmd::Merge, false));
                            v.push((format!("'{cur}'을(를) '{n}' 위로 리베이스"), MenuCmd::Rebase, false));
                        }
                        v.push((format!("'{n}' 올리기"), MenuCmd::Push, false));
                        v.extend(self.remote_branch_menu(n));
                        v.push(("이름 복사".to_string(), MenuCmd::CopyName, false));
                        if !is_current {
                            v.push((format!("'{n}' 삭제…"), MenuCmd::Delete, true));
                        }
                        v
                    }
                    RefKind::Remote => vec![
                        ("커밋 보기".to_string(), MenuCmd::Show, false),
                        ("로컬 브랜치로 체크아웃".to_string(), MenuCmd::Checkout, false),
                        (format!("'{n}'에서 새 브랜치…"), MenuCmd::NewBranch, false),
                        (format!("'{n}'을(를) '{cur}'에 병합"), MenuCmd::Merge, false),
                        (format!("'{cur}'을(를) '{n}' 위로 리베이스"), MenuCmd::Rebase, false),
                        ("이름 복사".to_string(), MenuCmd::CopyName, false),
                        (format!("원격에서 '{n}' 삭제…"), MenuCmd::DeleteRemote, true),
                    ],
                    RefKind::Tag | RefKind::Head => vec![
                        ("커밋 보기".to_string(), MenuCmd::Show, false),
                        ("이 태그로 체크아웃 (detached)".to_string(), MenuCmd::CheckoutDetached, false),
                        (format!("'{n}'에서 새 브랜치…"), MenuCmd::NewBranch, false),
                        ("이름 복사".to_string(), MenuCmd::CopyName, false),
                        (format!("태그 '{n}' 올리기 (push)"), MenuCmd::PushTag, false),
                        (format!("태그 '{n}' 삭제…"), MenuCmd::Delete, true),
                    ],
                    RefKind::Stash => Vec::new(),
                }
            }
            MenuTarget::Commits(rows) if rows.len() > 1 => {
                let n = rows.len();
                vec![
                    (format!("커밋 {n}개 체리픽"), MenuCmd::CherryPick, false),
                    (format!("커밋 {n}개 되돌리기 (revert)…"), MenuCmd::Revert, false),
                    ("커밋 ID 복사".to_string(), MenuCmd::CopyIds, false),
                    ("짧은 ID 복사".to_string(), MenuCmd::CopyShortIds, false),
                    ("커밋 메시지 복사".to_string(), MenuCmd::CopyMessages, false),
                ]
            }
            MenuTarget::Commits(rows) => {
                let mut v = vec![
                    ("이 커밋 체크아웃 (detached)".to_string(), MenuCmd::Checkout, false),
                    ("여기서 새 브랜치…".to_string(), MenuCmd::NewBranch, false),
                    ("태그 만들기…".to_string(), MenuCmd::CreateTag, false),
                    (format!("'{cur}'에 체리픽"), MenuCmd::CherryPick, false),
                    ("되돌리기 (revert)…".to_string(), MenuCmd::Revert, false),
                ];
                // Interactive rebase works on the checked-out branch's own commits.
                if rows.first().is_some_and(|&r| self.history.as_ref().is_some_and(|h| h.is_on_head(r) && !h.is_stash(r))) {
                    v.push(("여기부터 커밋 정리 (rebase -i)…".to_string(), MenuCmd::CleanupFromHere, false));
                }
                v.extend([
                    ("커밋 ID 복사".to_string(), MenuCmd::CopyIds, false),
                    ("짧은 ID 복사".to_string(), MenuCmd::CopyShortIds, false),
                    ("커밋 메시지 복사".to_string(), MenuCmd::CopyMessages, false),
                    (format!("'{cur}'을(를) 여기로 리셋 (변경 유지)…"), MenuCmd::ResetMixed, true),
                    (format!("'{cur}'을(를) 여기로 리셋 (모두 버림)…"), MenuCmd::ResetHard, true),
                ]);
                v
            }
            MenuTarget::Path(path) => {
                let mut v = vec![("파일 이력".to_string(), MenuCmd::FileHistory, false)];
                if self.files.iter().any(|f| f.path == *path && f.kind != cli::ChangeKind::Deleted) {
                    v.push(("줄마다 작성자 보기 (blame)".to_string(), MenuCmd::Blame, false));
                }
                v.extend([
                    ("경로 복사".to_string(), MenuCmd::CopyPath, false),
                    ("전체 경로 복사".to_string(), MenuCmd::CopyFullPath, false),
                    ("이름 복사".to_string(), MenuCmd::CopyName, false),
                ]);
                v
            }
            MenuTarget::Remote(_) => self.remote_menu_items(),
            MenuTarget::Worktree(ix) => self.worktree_menu_items(*ix),
            MenuTarget::Stash(_) => vec![
                ("보기".to_string(), MenuCmd::Show, false),
                ("적용".to_string(), MenuCmd::StashApply, false),
                ("꺼내기 (적용 후 삭제)".to_string(), MenuCmd::StashPop, false),
                ("이름 바꾸기…".to_string(), MenuCmd::Rename, false),
                ("이름 복사".to_string(), MenuCmd::CopyName, false),
                ("삭제…".to_string(), MenuCmd::StashDrop, true),
            ],
        }
    }

    fn run_menu(&mut self, target: MenuTarget, cmd: MenuCmd, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        cx.notify();
        let r = match target {
            MenuTarget::Commits(rows) => {
                self.commit_action(rows, cmd, window, cx);
                return;
            }
            MenuTarget::Stash(i) => {
                match cmd {
                    MenuCmd::Show => self.select_stash(i, cx),
                    MenuCmd::StashApply => self.stash_op(i, "apply", window, cx),
                    MenuCmd::StashPop => self.stash_op(i, "pop", window, cx),
                    MenuCmd::StashDrop => self.stash_op(i, "drop", window, cx),
                    MenuCmd::Rename => {
                        if let Some(entry) = self.stashes.get(i).cloned() {
                            let (prefix, title) = match entry.message.split_once(": ") {
                                Some((p, rest)) if p.starts_with("On ") || p.starts_with("WIP on ") => (format!("{p}: "), rest.to_string()),
                                _ => (String::new(), entry.message.clone()),
                            };
                            self.open_name_prompt("임시저장 이름 바꾸기", NameAction::RenameStash { entry, prefix }, &title, window, cx);
                        }
                    }
                    MenuCmd::CopyName => {
                        if let Some(s) = self.stashes.get(i) {
                            cx.write_to_clipboard(ClipboardItem::new_string(s.name.clone()));
                        }
                    }
                    _ => {}
                }
                return;
            }
            MenuTarget::Path(path) => {
                match cmd {
                    MenuCmd::FileHistory => return self.open_file_history(path, cx),
                    MenuCmd::Blame => {
                        if let Some(id) = self.detail.as_ref().map(|d| d.id) {
                            self.open_blame(path, id, cx);
                        }
                        return;
                    }
                    _ => {}
                }
                let text = match cmd {
                    MenuCmd::CopyPath => path,
                    MenuCmd::CopyFullPath => match self.repo.as_ref() {
                        Some(r) => r.workdir().join(&path).to_string_lossy().into_owned(),
                        None => path,
                    },
                    MenuCmd::CopyName => path.rsplit('/').next().unwrap_or(&path).to_string(),
                    _ => return,
                };
                self.copy(text, cx);
                return;
            }
            MenuTarget::Remote(name) => {
                if let MenuCmd::Remote(c) = cmd {
                    self.run_remote_cmd(c, name, window, cx);
                }
                return;
            }
            MenuTarget::Worktree(ix) => {
                self.run_worktree_menu(ix, cmd, window, cx);
                return;
            }
            MenuTarget::Ref(r) => r,
        };
        let name = r.name.to_string();
        match cmd {
            MenuCmd::Show => self.jump_to(r.target, cx),
            MenuCmd::Checkout => self.checkout(&r, cx),
            MenuCmd::CheckoutDetached => self.run_git("체크아웃", move |wd| cli::checkout_detached(wd, &name), cx),
            MenuCmd::NewBranch => self.open_name_prompt("새 브랜치", NameAction::NewBranch { start: name }, "", window, cx),
            MenuCmd::Rename => {
                self.open_name_prompt("브랜치 이름 바꾸기", NameAction::Rename { old: name.clone() }, &name, window, cx)
            }
            MenuCmd::Merge => self.run_git_undoable("병합", UndoPlan::Head(UndoMode::Keep), move |wd| cli::merge(wd, &name), cx),
            MenuCmd::PushTag => self.push_tag(name, cx),
            MenuCmd::Rebase => {
                let cur = self.head_branch.clone().unwrap_or_else(|| "HEAD".into());
                let msg = format!("'{cur}'을(를) '{name}' 위로 리베이스할까요?");
                self.confirm(msg, "커밋 기록이 새로 쓰입니다. 이미 올린 브랜치라면 강제로 올리기(force push)가 필요할 수 있습니다.", "리베이스", window, cx, move |this, cx| {
                    this.run_git_undoable("리베이스", UndoPlan::Head(UndoMode::Keep), move |wd| cli::rebase(wd, &name), cx)
                });
            }
            MenuCmd::Push => self.push_branch_to_remote(name, false, window, cx),
            MenuCmd::Remote(c) => self.run_remote_cmd(c, name, window, cx),
            MenuCmd::CopyName => cx.write_to_clipboard(ClipboardItem::new_string(name)),
            MenuCmd::Delete if r.kind == RefKind::Local => self.delete_branch(name, window, cx),
            MenuCmd::Delete => {
                let msg = format!("태그 '{name}'을(를) 삭제할까요?");
                self.confirm(msg, "로컬 태그만 삭제합니다.", "삭제", window, cx, move |this, cx| {
                    this.run_git("태그 삭제", move |wd| cli::delete_tag(wd, &name), cx)
                });
            }
            MenuCmd::DeleteRemote => {
                let msg = format!("원격 브랜치 '{name}'을(를) 삭제할까요?");
                self.confirm(msg, "원격 저장소에서 브랜치가 지워지고, 다른 사람에게도 영향을 줍니다.", "원격에서 삭제", window, cx, move |this, cx| {
                    this.net_delete_remote_branch(name, cx)
                });
            }
            _ => {}
        }
    }

    /// Native confirmation dialog; `then` runs if the first button is chosen.
    fn confirm(
        &mut self,
        message: String,
        detail: &str,
        ok: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let answer = window.prompt(PromptLevel::Warning, &message, Some(detail), &[ok, "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |this, cx| then(this, cx)).ok();
            }
        })
        .detach();
    }

    /// Delete a local branch; if git refuses because it is unmerged, offer force delete.
    fn delete_branch(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        let tip = self.refs.iter().find(|r| r.kind == RefKind::Local && *r.name == *name).map(|r| r.target);
        let msg = format!("브랜치 '{name}'을(를) 삭제할까요?");
        let answer = window.prompt(PromptLevel::Warning, &msg, None, &["삭제", "취소"], cx);
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let n = name.clone();
            let wd = workdir.clone();
            let res = cx.background_executor().spawn(async move { cli::delete_branch(&wd, &n, false) }).await;
            match res {
                Ok(()) => {
                    this.update(cx, |this, cx| {
                        this.message = Some(format!("'{name}' 삭제 완료").into());
                        if let Some(id) = tip {
                            let undo = gitnamoo_core::undo::Undo::RestoreBranch { name: name.clone(), id };
                            this.show_undo(format!("'{name}' 삭제 완료"), undo, cx);
                        }
                        this.reload(cx);
                    })
                    .ok();
                }
                Err(e) if format!("{e:#}").contains("not fully merged") => {
                    let force = window_handle.update(cx, |_, window, cx| {
                        window.prompt(
                            PromptLevel::Critical,
                            &format!("'{name}'은(는) 아직 병합되지 않았습니다."),
                            Some("강제로 삭제하면 이 브랜치에만 있는 커밋을 잃을 수 있습니다."),
                            &["강제 삭제", "취소"],
                            cx,
                        )
                    });
                    if let Ok(force) = force
                        && force.await == Ok(0)
                    {
                        this.update(cx, |this, cx| match tip {
                            Some(id) => {
                                let plan = UndoPlan::Branch { name: name.clone(), id };
                                this.run_git_undoable("브랜치 강제 삭제", plan, move |wd| cli::delete_branch(wd, &name, true), cx)
                            }
                            None => this.run_git("브랜치 강제 삭제", move |wd| cli::delete_branch(wd, &name, true), cx),
                        })
                        .ok();
                    }
                }
                Err(e) => {
                    this.update(cx, |this, cx| this.report("브랜치 삭제", format!("{e:#}"), cx)).ok();
                }
            }
        })
        .detach();
    }

    fn open_name_prompt(&mut self, title: &str, action: NameAction, initial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if matches!(action, NameAction::RenameStash { .. }) { "임시저장 이름" } else { "브랜치 이름" };
        let input = cx.new(|cx| TextInput::new(placeholder, cx));
        if !initial.is_empty() {
            let text = initial.to_string();
            input.update(cx, |i, cx| {
                use gpui::EntityInputHandler;
                i.replace_text_in_range(None, &text, window, cx)
            });
        }
        let sub = cx.subscribe_in(&input, window, |this, _, _: &EnterPressed, window, cx| this.submit_name(window, cx));
        input.update(cx, |i, cx| i.focus(window, cx));
        self.name_prompt = Some(NamePrompt { title: title.to_string(), action, input, checkout: true, _sub: sub });
        cx.notify();
    }

    fn submit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.name_prompt.take() else { return };
        let name = p.input.read(cx).text().trim().to_string();
        window.focus(&self.focus, cx);
        if name.is_empty() {
            cx.notify();
            return;
        }
        match p.action {
            NameAction::NewBranch { start } => {
                let checkout = p.checkout;
                self.run_git("브랜치 만들기", move |wd| cli::create_branch(wd, &name, &start, checkout), cx)
            }
            NameAction::Rename { old } => {
                if old != name {
                    self.run_git("이름 바꾸기", move |wd| cli::rename_branch(wd, &old, &name), cx)
                }
            }
            NameAction::RenameStash { entry, prefix } => {
                let message = format!("{prefix}{name}");
                if message != entry.message {
                    self.run_git("임시저장 이름 바꾸기", move |wd| cli::stash_rename(wd, &entry, &message), cx)
                }
            }
        }
        cx.notify();
    }

    fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let target = menu.target.clone();
        let mut list = div()
            .id("context-menu")
            .min_w(px(220.))
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .shadow_lg()
            .text_sm()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }));
        for (i, (label, cmd, danger)) in self.menu_items(&target).into_iter().enumerate() {
            if danger {
                list = list.child(div().my_1().border_t_1().border_color(theme::border()));
            }
            let t = target.clone();
            list = list.child(
                div()
                    .id(("menu-item", i))
                    .px_3()
                    .py(px(4.))
                    .mx_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(danger, |d| d.text_color(theme::danger()))
                    .hover(|s| s.bg(theme::accent()).text_color(theme::on_accent()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.run_menu(t.clone(), cmd, window, cx))),
            );
        }
        Some(gpui::deferred(gpui::anchored().position(menu.pos).snap_to_window().child(list)).into_any_element())
    }

    fn render_name_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.name_prompt.as_ref()?;
        let is_new = matches!(p.action, NameAction::NewBranch { .. });
        let start = match &p.action {
            NameAction::NewBranch { start } => format!("시작점: {start}"),
            NameAction::Rename { old } => format!("현재 이름: {old}"),
            NameAction::RenameStash { entry, .. } => format!("{} · {}", entry.name, entry.message),
        };
        let checkout = p.checkout;
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(p.input.clone())
            .when(is_new, |d| {
                d.child(
                    div()
                        .id("checkout-after")
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(14.))
                                .rounded_sm()
                                .border_1()
                                .border_color(if checkout { theme::accent() } else { theme::border() })
                                .when(checkout, |d| d.bg(theme::accent()))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::on_accent())
                                .text_xs()
                                .child(if checkout { "✓" } else { "" }),
                        )
                        .child("만든 뒤 체크아웃")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(p) = this.name_prompt.as_mut() {
                                p.checkout = !p.checkout;
                            }
                            cx.notify();
                        })),
                )
            });
        let close = self.modal_close(cx, |this, window, cx| {
            this.name_prompt = None;
            window.focus(&this.focus, cx);
            cx.notify();
        });
        let cancel = close.clone();
        Some(
            modal::Modal::dialog("name-dialog", p.title.clone(), 400., body, close)
                .subtitle(start)
                .footer(
                    div()
                        .flex()
                        .gap_2()
                        .child(modal::button("name-cancel", "취소", false, move |_, w, cx| cancel(w, cx)))
                        .child(modal::button("name-ok", "확인", true, cx.listener(|this, _, window, cx| this.submit_name(window, cx)))),
                )
                .render(),
        )
    }

    /// Show/hide the terminal panel; the first time, open a shell in the repo folder.
    /// Hiding keeps the shells running.
    fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workdir) = self.repo.as_ref().map(|r| r.workdir().to_path_buf()) else { return };
        self.terminal_open = !self.terminal_open;
        if self.terminal_open {
            // One panel on the right at a time.
            if self.reflog_open() {
                self.hx.panel = None;
            }
            let panel = self.terminal.get_or_insert_with(|| cx.new(|cx| TerminalPanel::new(workdir, window, cx))).clone();
            panel.update(cx, |p, cx| p.focus_active(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        self.save_layout();
        cx.notify();
    }

    // -------------------------------------------------------- text selection

    /// Text wrapped so it can be selected with the mouse and copied with ⌘C.
    fn selectable(&self, doc: Doc, line: u32, text: impl Into<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        self.selection.text(doc, line, text, cx)
    }

    fn copy_text(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        let text = match self.mode {
            Mode::Changes => self.changes_view.read(cx).selected_text().or_else(|| self.selection.selected_text()),
            _ => self.selection.selected_text().or_else(|| self.code_view.read(cx).selected_text()),
        };
        if let Some(t) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(t));
            self.message = Some("복사했습니다".into());
            cx.notify();
        }
    }

    fn toggle_section(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_string());
        }
        self.save_layout();
        cx.notify();
    }

    fn set_inspector_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        self.inspector_tab = tab;
        self.save_layout();
        cx.notify();
    }

    fn on_drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.drag_to(ev.position) {
            cx.notify();
            return;
        }
        let Some(drag) = self.drag else { return };
        if !ev.dragging() {
            // Button released outside the window.
            self.end_drag(cx);
            return;
        }
        let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
        match drag {
            Drag::Column { col, start_x, start_w } => {
                let dx = x - start_x;
                match col {
                    // The graph grows to the right; the others sit right of the flexible
                    // description column, so dragging their left edge leftwards grows them.
                    Col::Graph => self.cols.graph = Some((start_w + dx).clamp(30.0, 600.0)),
                    Col::Author => self.cols.author = (start_w - dx).clamp(60.0, 400.0),
                    Col::Date => self.cols.date = (start_w - dx).clamp(60.0, 300.0),
                    Col::Sha => self.cols.sha = (start_w - dx).clamp(40.0, 300.0),
                }
            }
            Drag::Inspector { start_y, start_h } => {
                let max = f32::from(window.viewport_size().height) - 200.0;
                self.inspector_h = (start_h + (start_y - y)).clamp(MIN_INSPECTOR_H, max.max(MIN_INSPECTOR_H));
            }
            Drag::Terminal { start_x, start_w } => {
                let max = (f32::from(window.viewport_size().width) - 400.0).max(280.0);
                self.terminal_w = (start_w - (x - start_x)).clamp(280.0, max);
            }
            Drag::Sidebar { start_x, start_w } => {
                self.sidebar_w = (start_w + x - start_x).clamp(160.0, 520.0);
            }
            Drag::CodeFiles { start_x, start_w } => {
                self.code_files_w = (start_w + x - start_x).clamp(160.0, 800.0);
            }
        }
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.selection.end_drag();
        if let Some(d) = self.drag.take() {
            self.save_layout();
            let _ = d;
            cx.notify();
        }
    }

    fn start_column_drag(&mut self, col: Col, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let start_w = match col {
            Col::Graph => self.graph_width(),
            Col::Author => self.cols.author,
            Col::Date => self.cols.date,
            Col::Sha => self.cols.sha,
        };
        self.drag = Some(Drag::Column { col, start_x: f32::from(ev.position.x), start_w });
        cx.stop_propagation();
    }

    fn render_stash_header(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.stashes[ix];
        let busy = self.busy.is_some();
        fn button(
            ix: usize,
            id: &'static str,
            label: &'static str,
            op: &'static str,
            busy: bool,
            cx: &mut Context<RepoView>,
        ) -> impl IntoElement {
            small_button(id.into(), label, busy, cx.listener(move |this, _, window, cx| this.stash_op(ix, op, window, cx)))
        }
        div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(40.))
            .px_3()
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::sidebar_bg())
            .child(icon(icons::STASH, theme::text()))
            .child(div().font_weight(FontWeight::MEDIUM).child(st.name.clone()))
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(theme::text_muted()).child(st.message.clone()))
            .child(button(ix, "stash-apply", "적용", "apply", busy, cx))
            .child(button(ix, "stash-pop", "꺼내기 (적용 후 삭제)", "pop", busy, cx))
            .child(button(ix, "stash-drop", "삭제", "drop", busy, cx))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("sidebar")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .bg(theme::sidebar_bg())
            .border_r_1()
            .border_color(theme::border())
            .px(px(SIDE_INSET))
            .pt(px(10.))
            .pb(px(16.))
            .gap(px(2.))
            .text_size(px(13.))
            .text_color(theme::text_soft());

        list = list
            .child(self.render_current_branch(cx))
            .when(self.agents.filter_open, |d| d.child(self.render_branch_filter(cx)));
        let filtering = !self.agents_filter_empty(cx);
        if filtering && self.sidebar_match_count(cx) == 0 {
            list = list.child(
                div().px(px(SIDE_PAD)).py(px(12.)).text_size(px(12.)).text_color(theme::text_dim()).child("일치하는 항목이 없습니다"),
            );
        }

        for (kind, key, title) in
            [(RefKind::Local, "local", "브랜치"), (RefKind::Remote, "remote", "원격 브랜치"), (RefKind::Tag, "tag", "태그")]
        {
            let items: Vec<&RefLabel> = self.refs.iter().filter(|r| r.kind == kind).collect();
            if items.is_empty() || (filtering && !items.iter().any(|r| self.sidebar_matches(&[&r.name], cx))) {
                continue;
            }
            let collapsed = self.collapsed.contains(key) && !filtering;
            // Local branches are one block so the tour can point at them.
            let mut block = div().id(SharedString::from(format!("refs-{key}"))).relative().flex().flex_col().gap(px(2.));
            block = block.child(section_header(key, title, items.len(), collapsed, cx));
            if kind == RefKind::Local {
                block = block.child(tour_view::anchor("branches"));
            }
            if collapsed {
                list = list.child(block);
                continue;
            }
            block = self.render_ref_items(kind, items, block, cx);
            list = list.child(block);
        }

        list = self.render_remotes_section(list, cx);
        list = self.render_worktrees(list, cx);
        list = self.render_submodules(list, cx);

        let stash_collapsed = self.collapsed.contains("stash") && !filtering;
        let stash_shown = !self.stashes.is_empty() && (!filtering || self.stashes.iter().any(|st| self.sidebar_matches(&[&st.message], cx)));
        if stash_shown {
            list = list.child(section_header("stash", "임시저장", self.stashes.len(), stash_collapsed, cx));
        }
        if stash_shown && !stash_collapsed {
            for (i, st) in self.stashes.iter().enumerate() {
                if !self.sidebar_matches(&[&st.message], cx) {
                    continue;
                }
                let active = self.mode == Mode::Stash(i);
                list = list.child(
                    side_row(SharedString::from(format!("stash-{i}")))
                        .when(active, |d| d.bg(theme::selection()).text_color(theme::text()))
                        .when(!active, |d| d.hover(|s| s.bg(theme::hover())))
                        .child(icon(icons::STASH, theme::text_muted()))
                        .child(div().min_w_0().truncate().child(stash_title(&st.message)))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_menu(MenuTarget::Stash(i), ev, cx)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.select_stash(i, cx))),
                );
            }
        }
        div()
            .relative()
            .w(px(self.sidebar_w))
            .flex_shrink_0()
            .h_full()
            .child(list)
            .child(scrollbar::Scrollbar::vertical("sidebar-sb", self.sidebar_scroll.clone()))
    }

    /// Top of the sidebar: the checked-out branch (selectable) and how it stands against its upstream.
    fn render_current_branch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let detached = self.head_branch.is_none();
        let (status, warn): (String, bool) = match (self.ahead_behind, detached) {
            (_, true) => ("브랜치가 아닌 커밋을 보고 있습니다".into(), true),
            (None, false) => ("업스트림 없음 · 올리면 원격에 연결됩니다".into(), false),
            (Some((0, 0)), false) => ("원격과 같습니다".into(), false),
            (Some((a, b)), false) => {
                let mut parts = Vec::new();
                if b > 0 {
                    parts.push(format!("받을 커밋 {b}"));
                }
                if a > 0 {
                    parts.push(format!("올릴 커밋 {a}"));
                }
                (parts.join(" · "), false)
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(3.))
            .px(px(SIDE_PAD))
            .py(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text_muted()).child("현재 브랜치"))
                    .child(self.branch_search_button(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(SIDE_GAP))
                    .min_w_0()
                    .child(svg().path(icons::BRANCH).size(px(14.)).flex_shrink_0().text_color(theme::accent()))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .truncate()
                            // A selection here replaces one in the changes screen, so ⌘C copies this.
                            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                                this.changes_view.update(cx, |c, cx| c.clear_selection(cx));
                            }))
                            .child(self.selectable(HEADER_DOC, 0, self.branch_label(), cx)),
                    ),
            )
            .child(
                div()
                    .pl(px(14. + SIDE_GAP))
                    .text_size(px(11.))
                    .text_color(if warn { theme::warn_fg() } else { theme::text_muted() })
                    .truncate()
                    .child(status),
            )
    }

    fn render_commits(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(history) = self.history.clone() else {
            return div().flex_1().into_any_element();
        };
        if let Some(rows) = self.search_rows() {
            return self.render_filtered_commits(rows, cx);
        }
        let count = history.len();
        let cols = self.cols;
        let graph_w = self.graph_width();

        let list = uniform_list(
            "commits",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let in_commits = this.mode == Mode::Commits;
                let (multi, primary) = (this.multi.clone(), this.selected);
                let is_sel = move |ix: usize| {
                    in_commits && if multi.len() > 1 { multi.contains(&ix) } else { primary == Some(ix) }
                };
                let Some(repo) = this.repo.as_mut() else { return Vec::new() };
                // One extra row on each side: curves that change lanes span two rows.
                let first = range.start.saturating_sub(1);
                let mut graph_rows = history.graph_rows(first..range.end + 1);
                let trunk = this.trunk;
                let now = date::now();
                let head_branch = this.head_branch.clone();
                // The row above the first visible one, if it was fetched.
                let mut above = (first < range.start).then(|| {
                    let r = std::mem::take(&mut graph_rows[0]);
                    (r.lower, r.lane, r.color)
                });
                range
                    .map(|ix| {
                        let at = ix - first;
                        // Rows are visited in order: read the neighbours, then move this
                        // row out (the row above was moved last time, so carry its tail).
                        let next_upper = graph_rows.get(at + 1).map(|r| r.upper.clone());
                        let row = graph_rows.get_mut(at).map(std::mem::take).unwrap_or_default();
                        let (prev_lower, prev_node) = match above.replace((row.lower.clone(), row.lane, row.color)) {
                            Some((lower, lane, color)) => (Some(lower), Some((lane, color))),
                            None => (None, None),
                        };
                        let graph_cell = graph_paint::Cell {
                            row,
                            prev_lower,
                            next_upper,
                            prev_node,
                            trunk: trunk.filter(|_| history.head_row.is_some_and(|h| ix as u32 >= h)),
                            is_head: history.head_row == Some(ix as u32),
                            ring: if is_sel(ix) { theme::selection().into() } else { theme::bg().into() },
                        };
                        let id = history.ids[ix];
                        let s = repo.summary(id);
                        let is_head = history.head_row == Some(ix as u32);
                        let chips = history.labels.get(&(ix as u32)).map(|l| chips(l, head_branch.as_deref())).unwrap_or_default();
                        let is_stash = history.is_stash(ix);
                        let dim = history.head_row.is_some() && !history.is_on_head(ix) && !is_stash;
                        commit_row(ix, id, s, chips, dim, graph_cell, cols, graph_w, is_head, is_sel(ix), now, cx)
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.commit_scroll)
        .flex_1()
        .h_full();

        // Column splitters sit in the gaps between the row's columns (px_2 + gap_2 = 8px each).
        let (pad, gap) = (8.0, 8.0);
        let right_of_sha = pad + cols.sha;
        let right_of_date = right_of_sha + gap + cols.date;
        let right_of_author = right_of_date + gap + cols.author;
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(scrollbar::with_vertical("commit-sb", list, scrollbar::base(&self.commit_scroll)))
            .child(column_splitter(Col::Graph, ColEdge::Left(pad + graph_w), gap, cx))
            .child(column_splitter(Col::Author, ColEdge::Right(right_of_author), gap, cx))
            .child(column_splitter(Col::Date, ColEdge::Right(right_of_date), gap, cx))
            .child(column_splitter(Col::Sha, ColEdge::Right(right_of_sha), gap, cx))
            .into_any_element()
    }

    fn render_detail(&self, full: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.inspector_tab;
        let tab_button = |id: &'static str, label: SharedString, t: InspectorTab, cx: &mut Context<Self>| {
            let active = tab == t;
            div()
                .id(id)
                .h_full()
                .px_3()
                .flex()
                .items_center()
                .text_sm()
                .cursor_pointer()
                .border_b_2()
                .when(active, |d| d.border_color(theme::accent()).font_weight(FontWeight::MEDIUM))
                .when(!active, |d| {
                    d.border_color(gpui::transparent_black())
                        .text_color(theme::text_muted())
                        .hover(|s| s.text_color(theme::text()))
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_inspector_tab(t, cx)))
        };
        // Short hash · author · subject; selectable so it can be copied.
        let summary = self.detail.as_ref().map(|d| {
            let text = format!("{} · {} · {}", d.id.to_hex_with_len(7), d.author, d.message.lines().next().unwrap_or(""));
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(avatar(&d.author, &d.author_email, 16., cx))
                .child(self.selectable(Doc::Info(1000), 0, text, cx))
        });
        let tab_bar = div()
            .flex()
            .items_end()
            .gap_1()
            .h(px(32.))
            .px_2()
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            .border_b_1()
            .border_color(theme::border())
            .child(tab_button("tab-info", "정보".into(), InspectorTab::Info, cx))
            .child(tab_button("tab-code", format!("코드 ({})", self.files.len()).into(), InspectorTab::Code, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .overflow_hidden()
                    .children(summary),
            )
            .child(
                div()
                    .id("inspector-close")
                    .mb(px(4.))
                    .ml_1()
                    .size(px(22.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                    .child("✕")
                    .on_click(cx.listener(|this, _, _, cx| {
                        // In the stash view, closing returns to the commit list.
                        if matches!(this.mode, Mode::Stash(_)) {
                            this.mode = Mode::Commits;
                        } else {
                            this.inspector_open = false;
                        }
                        cx.notify();
                    })),
            );

        let body: AnyElement = match tab {
            InspectorTab::Info => self.render_info(cx).into_any_element(),
            InspectorTab::Code => self.render_code(cx).into_any_element(),
        };

        // Drag handle on the top edge resizes the inspector.
        let resize = splitter(
            "inspector-resize",
            false,
            true,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.drag = Some(Drag::Inspector { start_y: f32::from(ev.position.y), start_h: this.inspector_h });
                cx.stop_propagation();
            }),
        );

        div()
            .flex()
            .flex_col()
            .when(!full, |d| d.h(px(self.inspector_h)).flex_shrink_0())
            .when(full, |d| d.flex_1().min_h_0())
            .when(!full, |d| d.child(resize))
            .child(tab_bar)
            .child(div().flex_1().min_h_0().child(body))
    }

    /// Inspector for several selected commits: batch actions + the list.
    fn render_multi(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.multi.clone();
        let n = rows.len();
        let mut items = Vec::new();
        if let (Some(repo), Some(h)) = (self.repo.as_mut(), self.history.as_ref()) {
            for &r in &rows {
                let id = h.ids[r];
                let s = repo.summary(id);
                items.push((r, id, s, h.is_stash(r)));
            }
        }
        let has_stash = items.iter().any(|i| i.3);
        let busy = self.busy.is_some();
        let action = |id: &'static str, label: String, cmd: MenuCmd, primary: bool, cx: &mut Context<Self>| {
            let rows = rows.clone();
            div()
                .id(id)
                .px_3()
                .py(px(5.))
                .rounded_md()
                .text_sm()
                .border_1()
                .when(primary, |d| d.bg(theme::accent()).border_color(theme::accent()).text_color(theme::on_accent()))
                .when(!primary, |d| d.bg(theme::bg()).border_color(theme::border()))
                .when(busy, |d| d.opacity(0.5))
                .when(!busy, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.opacity(0.85))
                        .on_click(cx.listener(move |this, _, window, cx| this.commit_action(rows.clone(), cmd, window, cx)))
                })
                .child(label)
        };
        let cur = self.head_branch.clone().unwrap_or_else(|| "HEAD".into());
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(36.))
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            .border_b_1()
            .border_color(theme::border())
            .child(div().font_weight(FontWeight::MEDIUM).child(format!("커밋 {n}개 선택됨")))
            .child(div().flex_1().text_xs().text_color(theme::text_muted()).child(if cfg!(target_os = "macos") { "⌘/⌃ 클릭으로 추가·제외, ⇧ 클릭으로 범위 선택" } else { "Ctrl 클릭으로 추가·제외, Shift 클릭으로 범위 선택" }))
            .child(
                div()
                    .id("multi-clear")
                    .px_2()
                    .rounded_sm()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .child("선택 해제")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let keep = this.selected;
                        this.multi.clear();
                        if let Some(ix) = keep {
                            this.selected = None;
                            this.select(ix, cx);
                        }
                        cx.notify();
                    })),
            );
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(theme::border())
            .child(action("multi-pick", format!("'{cur}'에 체리픽 ({n})"), MenuCmd::CherryPick, true, cx))
            .child(action("multi-revert", format!("되돌리기 ({n})"), MenuCmd::Revert, false, cx))
            .child(action("multi-ids", "커밋 ID 복사".into(), MenuCmd::CopyIds, false, cx))
            .child(action("multi-short", "짧은 ID 복사".into(), MenuCmd::CopyShortIds, false, cx))
            .child(action("multi-msg", "메시지 복사".into(), MenuCmd::CopyMessages, false, cx))
            .when(has_stash, |d| {
                d.child(div().w_full().text_xs().text_color(theme::text_muted()).child("임시저장 행은 체리픽·되돌리기에서 제외됩니다."))
            });
        let mut list = div().id("multi-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.multi_scroll).py_1();
        for (r, id, s, stash) in items {
            let (summary, author) = s.map(|s| (s.summary.to_string(), s.author.to_string())).unwrap_or_default();
            list = list.child(
                div()
                    .id(("multi-row", r))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py(px(3.))
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .child(div().w(px(64.)).flex_shrink_0().font_family(theme::MONO).text_xs().text_color(theme::text_muted()).child(id.to_hex_with_len(7).to_string()))
                    .child(div().flex_1().min_w_0().truncate().when(stash, |d| d.text_color(theme::text_dim())).child(summary))
                    .child(div().w(px(140.)).flex_shrink_0().truncate().text_xs().text_color(theme::text_muted()).child(author))
                    .on_click(cx.listener(move |this, _, _, _| this.commit_scroll.scroll_to_item(r, ScrollStrategy::Center))),
            );
        }
        // Drag the top edge to resize, like the single-commit inspector.
        let resize = splitter(
            "multi-resize",
            false,
            true,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.drag = Some(Drag::Inspector { start_y: f32::from(ev.position.y), start_h: this.inspector_h });
                cx.stop_propagation();
            }),
        );
        div()
            .flex()
            .flex_col()
            .h(px(self.inspector_h))
            .flex_shrink_0()
            .child(resize)
            .child(header)
            .child(actions)
            .child(scrollbar::with_vertical("multi-sb", list, self.multi_scroll.clone()))
    }

    /// 정보 tab: who/when/parents/refs, the full message, and the changed file list.
    fn render_info(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(d) = &self.detail else { return div().id("info").into_any_element() };
        let row = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .gap_3()
                .py(px(3.))
                .child(div().w(px(64.)).flex_shrink_0().text_color(theme::text_muted()).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let mut block = 0u32;
        let mut text = |s: String, cx: &mut Context<Self>| {
            block += 1;
            self.selectable(Doc::Info(block), 0, s, cx)
        };

        let mut parents = div().flex().flex_wrap().gap_2();
        for (i, p) in d.parents.iter().enumerate() {
            let target = *p;
            parents = parents.child(
                div()
                    .id(("parent", i))
                    .font_family(theme::MONO)
                    .text_xs()
                    .text_color(theme::accent())
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(p.to_hex_with_len(10).to_string())
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to(target, cx))),
            );
        }

        let labels = self
            .history
            .as_ref()
            .and_then(|h| h.row_of(&d.id).and_then(|r| h.labels.get(&r)).cloned())
            .unwrap_or_default();
        let mut refs = div().flex().flex_wrap().gap_1();
        for c in chips(&labels, self.head_branch.as_deref()) {
            let note = c.synced_with.clone();
            refs = refs.child(chip_el(&c));
            if let Some(r) = note {
                refs = refs.child(div().text_xs().text_color(theme::text_muted()).child(format!("= {r}")));
            }
        }

        let same_committer = d.committer == d.author && d.committer_time == d.author_time;
        let committer_el = text(d.committer.clone(), cx);
        let commit_date_el = text(date::format_full_kst(d.committer_time.0), cx);
        let body = d.message.lines().skip(1).collect::<Vec<_>>().join("\n").trim().to_string();
        let has_body = !body.is_empty();
        let body_el = text(body, cx);
        let mut files = div().flex().flex_col();
        for (i, f) in self.files.iter().enumerate() {
            files = files.child(
                div()
                    .id(("info-file", i))
                    .flex()
                    .gap_2()
                    .py(px(2.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()))
                    .child(
                        div()
                            .w(px(14.))
                            .flex_shrink_0()
                            .font_family(theme::MONO)
                            .text_xs()
                            .text_color(change_color(f.kind))
                            .child(f.kind.letter()),
                    )
                    .child(div().min_w_0().truncate().child(f.path.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inspector_tab = InspectorTab::Code;
                        this.save_layout();
                        this.select_file(i, cx);
                    })),
            );
        }

        div()
            .id("info")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.info_scroll)
            .p_4()
            .text_color(theme::text_soft())
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(theme::text_soft()).whitespace_normal().child(
                text(d.message.lines().next().unwrap_or("").to_string(), cx),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(row("커밋", div().font_family(theme::MONO).text_xs().child(text(d.id.to_string(), cx)).into_any_element()))
                    .child(row(
                        "작성자",
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(avatar(&d.author, &d.author_email, 20., cx))
                            .child(text(format!("{} <{}>", d.author, d.author_email), cx))
                            .into_any_element(),
                    ))
                    .child(row("작성일", text(date::format_full_kst(d.author_time.0), cx)))
                    .when(!same_committer, |el| {
                        el.child(row("커미터", committer_el)).child(row("커밋일", commit_date_el))
                    })
                    .when_some(self.signature_label(d.id), |el, (label, color)| {
                        el.child(row("서명", div().text_color(color).child(label).into_any_element()))
                    })
                    .when(!d.parents.is_empty(), |el| el.child(row("부모", parents.into_any_element())))
                    .when(!labels.is_empty(), |el| el.child(row("참조", refs.into_any_element()))),
            )
            .when(has_body, |el| {
                el.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(theme::sidebar_bg())
                        .whitespace_normal()
                        .child(body_el),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child(format!("변경된 파일 ({})", self.files.len())),
                    )
                    .child(files),
            )
            .into_any_element()
            .into_wrapped(&self.info_scroll)
    }

    /// 코드 tab: changed files on the left, the selected file's diff on the right.
    fn render_code(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.files.clone();
        let selected_file = self.selected_file;
        let paths: Vec<(usize, &str)> = files.iter().enumerate().map(|(i, f)| (i, f.path.as_str())).collect();
        let rows: Arc<[Row]> = filetree::rows(&paths, filetree::current(cx), &self.code_collapsed).into();
        let file_list = uniform_list(
            "files",
            rows.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _w, cx| {
                range
                    .map(|row| {
                        let r = &rows[row];
                        let base = div()
                            .id(row)
                            .w_full()
                            .h(px(22.))
                            .pl(px(12. + 16. * r.depth as f32))
                            .pr_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .cursor_pointer();
                        match &r.kind {
                            RowKind::Dir { path, name, collapsed } => {
                                let key = path.clone();
                                base.hover(|s| s.bg(theme::hover()))
                                    .child(div().w(px(10.)).text_xs().text_color(theme::text_muted()).child(if *collapsed { "▸" } else { "▾" }))
                                    .child(svg().path(icons::FOLDER).size(px(14.)).flex_shrink_0().text_color(theme::text_muted()))
                                    .child(div().min_w_0().truncate().child(name.clone()))
                                    .on_mouse_down(MouseButton::Right, {
                                        let dir = path.clone();
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            this.open_menu(MenuTarget::Path(dir.clone()), ev, cx)
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.code_collapsed.remove(&key) {
                                            this.code_collapsed.insert(key.clone());
                                        }
                                        cx.notify();
                                    }))
                            }
                            RowKind::File { ix, name } => {
                                let ix = *ix;
                                let f = &files[ix];
                                let sel = selected_file == Some(ix);
                                base.when(sel, |d| d.bg(theme::selection()))
                                    .when(!sel, |d| d.hover(|s| s.bg(theme::hover())))
                                    .child(
                                        div()
                                            .w(px(14.))
                                            .flex_shrink_0()
                                            .font_family(theme::MONO)
                                            .text_xs()
                                            .text_color(change_color(f.kind))
                                            .child(f.kind.letter()),
                                    )
                                    .child(div().min_w_0().text_ellipsis_start().whitespace_nowrap().overflow_hidden().child(name.clone()))
                                    .on_mouse_down(MouseButton::Right, {
                                        let path = f.path.clone();
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            this.open_menu(MenuTarget::Path(path.clone()), ev, cx)
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| this.select_file(ix, cx)))
                            }
                        }
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.file_scroll)
        .flex_1();
        let file_list = scrollbar::with_vertical("files-sb", file_list, scrollbar::base(&self.file_scroll));

        let list_header = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(28.))
            .px_3()
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::text_muted())
            .child(div().flex_1().child(format!("파일 {}개", self.files.len())))
            .children(self.render_file_tools(cx))
            .child(filetree::toggle("fv-code", cx));

        let left = div()
            .flex()
            .flex_col()
            .w(px(self.code_files_w))
            .flex_shrink_0()
            .h_full()
            .child(list_header)
            .child(file_list);
        let divider = splitter(
            "code-divider",
            true,
            true,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.drag = Some(Drag::CodeFiles { start_x: f32::from(ev.position.x), start_w: this.code_files_w });
            }),
        );

        let right = div().flex().flex_col().flex_1().min_w_0().h_full().child(self.code_view.clone());

        div().flex().size_full().child(left).child(divider).child(right)
    }
}

/// Author avatar: the Gravatar photo when available, otherwise the name's
/// first letter on a colour derived from the name.
fn avatar(name: &str, email: &str, size: f32, cx: &App) -> AnyElement {
    if let Some(path) = avatars::photo(email, cx) {
        return img(path).flex_shrink_0().size(px(size)).rounded_full().into_any_element();
    }
    letter_avatar(name, size).into_any_element()
}

fn letter_avatar(name: &str, size: f32) -> impl IntoElement {
    let hash = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let letter = name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let (fill, ink) = theme::avatar(hash);
    div()
        .flex_shrink_0()
        .size(px(size))
        .rounded_full()
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .text_color(ink)
        .text_size(px(size * 0.55))
        .font_weight(FontWeight::SEMIBOLD)
        .child(letter)
}

/// A ref label as drawn: a local branch that matches its remote counterpart is
/// one chip (with a cloud icon) instead of two.
#[derive(Clone, Debug)]
struct Chip {
    kind: RefKind,
    name: String,
    /// Local branch with a remote branch of the same name on the same commit.
    synced_with: Option<String>,
    /// The checked-out branch.
    current: bool,
}

fn chips(labels: &[RefLabel], head_branch: Option<&str>) -> Vec<Chip> {
    let mut used_remotes: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for l in labels.iter().filter(|l| l.kind == RefKind::Local) {
        // Prefer `origin/<name>`, else any `<remote>/<name>`.
        let remote = labels
            .iter()
            .filter(|r| r.kind == RefKind::Remote)
            .map(|r| &*r.name)
            .filter(|r| r.split_once('/').is_some_and(|(_, b)| b == &*l.name))
            .min_by_key(|r| !r.starts_with("origin/"));
        if let Some(r) = remote {
            used_remotes.push(r);
        }
        out.push(Chip {
            kind: RefKind::Local,
            name: l.name.to_string(),
            synced_with: remote.map(str::to_string),
            current: head_branch == Some(&*l.name),
        });
    }
    for l in labels.iter().filter(|l| l.kind != RefKind::Local) {
        if l.kind == RefKind::Remote && used_remotes.contains(&&*l.name) {
            continue;
        }
        out.push(Chip { kind: l.kind, name: l.name.to_string(), synced_with: None, current: false });
    }
    // Current branch first, then locals, remotes, tags.
    out.sort_by_key(|c| (!c.current, c.kind));
    out
}

fn chip_el(c: &Chip) -> impl IntoElement {
    let (bg, border, fg) = match c.kind {
        RefKind::Local => theme::chip_local(),
        RefKind::Remote => theme::chip_remote(),
        RefKind::Tag => theme::chip_tag(),
        RefKind::Head => theme::chip_head(),
        RefKind::Stash => theme::chip_stash(),
    };
    let small_icon = |path: &'static str, color: gpui::Rgba| svg().path(path).size(px(11.)).flex_shrink_0().text_color(color);
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(3.))
        .h(px(17.))
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        // Icons sit left of the name: remote (in sync) first, then current branch.
        .when(c.synced_with.is_some(), |d| d.child(small_icon(icons::CLOUD, fg)))
        .when(c.current, |d| d.child(small_icon(icons::CURRENT, fg)))
        .when(c.kind == RefKind::Stash, |d| d.child(small_icon(icons::STASH, fg)))
        .child(c.name.clone())
}

/// A header cell with a drag handle: on the right edge for the graph, on the left edge otherwise.
/// Where a column splitter sits: distance of its gap from the list's left or right edge.
#[derive(Clone, Copy)]
enum ColEdge {
    Left(f32),
    Right(f32),
}

/// A full-height splitter in the gap between two commit-list columns.
fn column_splitter(col: Col, edge: ColEdge, gap: f32, cx: &mut Context<RepoView>) -> impl IntoElement {
    let id = match col {
        Col::Graph => "col-graph",
        Col::Author => "col-author",
        Col::Date => "col-date",
        Col::Sha => "col-sha",
    };
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(gap))
        .map(|d| match edge {
            ColEdge::Left(x) => d.left(px(x)),
            ColEdge::Right(x) => d.right(px(x)),
        })
        .flex()
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .child(div().w(px(1.)).h_full().bg(gpui::Hsla::from(theme::border()).opacity(0.6)))
        .hover(|s| s.bg(gpui::Hsla::from(theme::accent()).opacity(0.3)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.start_column_drag(col, ev, cx)))
}

fn section_header(key: &'static str, title: &'static str, count: usize, collapsed: bool, cx: &mut Context<RepoView>) -> impl IntoElement {
    section_header_with(key, title, count, collapsed, None, cx)
}

/// A section header with an optional button at its right end.
fn section_header_with(
    key: &'static str,
    title: &'static str,
    count: usize,
    collapsed: bool,
    extra: Option<AnyElement>,
    cx: &mut Context<RepoView>,
) -> impl IntoElement {
    // Sections are set apart from their rows: space above, a small bold title,
    // a count pill, and the open/closed chevron at the right end.
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .pt(px(12.))
        .child(
            div()
                .id(SharedString::from(format!("section-{key}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(SIDE_PAD))
                .rounded(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::text_muted())
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                .tooltip(move |_, cx| tooltip(if collapsed { "펼치기" } else { "접기" }, cx))
                .child(title)
                .child(
                    div()
                        .px(px(5.))
                        .rounded_full()
                        .bg(theme::hover())
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child(count.to_string()),
                )
                .child(div().flex_1())
                .children(extra)
                .child(
                    svg()
                        .path(if collapsed { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN })
                        .size(px(11.))
                        .flex_shrink_0()
                        .text_color(theme::text_dim()),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(key, cx))),
        )
}

/// Sidebar geometry: the list is inset from the edges, every row pads its content
/// by the same amount and keeps a 16px leading column, so icons, chevrons and
/// names line up in two straight columns.
const SIDE_INSET: f32 = 8.0;
const SIDE_PAD: f32 = 8.0;
const SIDE_GAP: f32 = 8.0;

fn side_row(id: SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(SIDE_GAP))
        .h(px(26.))
        .px(px(SIDE_PAD))
        .rounded(px(6.))
        .cursor_pointer()
}

/// `On develop: WIP …` → `WIP …` (the branch is noise in a short list).
fn stash_title(message: &str) -> String {
    match message.split_once(": ") {
        Some((prefix, rest)) if prefix.starts_with("On ") || prefix.starts_with("WIP on ") => rest.to_string(),
        _ => message.to_string(),
    }
}

/// One side of the 작업사항 / 커밋들 switch in the toolbar.
#[allow(clippy::too_many_arguments)]
fn mode_tab(
    id: &'static str,
    icon_path: &'static str,
    label: &'static str,
    badge: Option<usize>,
    active: bool,
    tip: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(26.))
        .px_2p5()
        .flex()
        .items_center()
        .gap_1p5()
        .rounded(px(5.))
        .text_sm()
        .cursor_pointer()
        .when(active, |d| d.bg(theme::selection()).font_weight(FontWeight::MEDIUM).text_color(theme::text()))
        .when(!active, |d| d.text_color(theme::text_soft()).hover(|s| s.bg(theme::hover())))
        .tooltip(move |_, cx| tooltip(tip, cx))
        .child(icon(icon_path, if active { theme::accent() } else { theme::text_soft() }))
        .child(div().whitespace_nowrap().child(label))
        .when_some(badge, |d, n| {
            d.child(
                div()
                    .flex_shrink_0()
                    .h(px(18.))
                    .min_w(px(18.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::on_accent())
                    .bg(theme::accent())
                    .child(n.to_string()),
            )
        })
        .on_click(on_click)
}

/// A pane splitter: a hairline (or nothing, when the pane already has a border)
/// that takes at most 1px of layout. The 5px grab area reaches back over the
/// pane before it, which is painted earlier, so the grab is always on top.
pub fn splitter(
    id: &'static str,
    left_right: bool,
    line: bool,
    on_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let size = if line { px(1.) } else { px(0.) };
    let grab = div()
        .id(id)
        .absolute()
        .when(left_right, |d| d.top_0().bottom_0().right_0().w(px(5.)).cursor(CursorStyle::ResizeLeftRight))
        .when(!left_right, |d| d.left_0().right_0().bottom_0().h(px(5.)).cursor(CursorStyle::ResizeUpDown))
        .hover(|s| s.bg(gpui::Hsla::from(theme::accent()).opacity(0.3)))
        .on_mouse_down(MouseButton::Left, on_down);
    div()
        .relative()
        .flex_shrink_0()
        .when(left_right, |d| d.w(size).h_full())
        .when(!left_right, |d| d.h(size).w_full())
        .when(line, |d| d.bg(theme::border()))
        .child(grab)
}

fn icon(path: &'static str, color: impl Into<gpui::Hsla>) -> impl IntoElement {
    svg().path(path).size(px(16.)).flex_shrink_0().text_color(color.into())
}

/// Small hover label.
struct Tooltip(&'static str);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(px(300.))
            .whitespace_normal()
            .rounded_md()
            .bg(theme::text())
            .text_xs()
            .text_color(theme::on_accent())
            .shadow_md()
            .child(self.0)
    }
}

pub fn tooltip(text: &'static str, cx: &mut App) -> gpui::AnyView {
    cx.new(|_| Tooltip(text)).into()
}

fn toolbar_button(
    id: &'static str,
    icon_path: &'static str,
    label: &'static str,
    hint: &'static str,
    badge: Option<u32>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .h(px(30.))
        .px_2p5()
        .rounded_md()
        .text_sm()
        .text_color(theme::text_soft())
        .tooltip(move |_, cx| tooltip(hint, cx))
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .active(|s| s.bg(theme::selection()))
                .on_click(on_click)
        })
        .child(icon(icon_path, theme::text_soft()))
        .child(label)
        .when_some(badge, |d, n| {
            d.child(
                div()
                    .px_1p5()
                    .rounded_full()
                    .text_xs()
                    .text_color(theme::on_accent())
                    .bg(theme::accent())
                    .child(n.to_string()),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn commit_row(
    ix: usize,
    id: ObjectId,
    summary: Option<gitnamoo_core::CommitSummary>,
    chips: Vec<Chip>,
    dim: bool,
    graph_cell: graph_paint::Cell,
    cols: Columns,
    graph_w: f32,
    is_head: bool,
    selected: bool,
    now: i64,
    cx: &mut Context<RepoView>,
) -> AnyElement {
    let (text, author, when) = match &summary {
        Some(s) => (s.summary.to_string(), s.author.to_string(), date::format_list(s.time, now)),
        None => (String::new(), String::new(), String::new()),
    };
    let email = summary.as_ref().map(|s| s.author_email.to_string()).unwrap_or_default();
    let mut desc = div().flex().items_center().gap_1().flex_1().min_w_0().overflow_hidden();
    for c in &chips {
        desc = desc.child(chip_el(c));
    }
    let (fg, muted) = if dim { (theme::text_dim(), theme::text_dim_muted()) } else { (theme::text(), theme::text_muted()) };
    desc = desc.child(
        div().min_w_0().truncate().text_color(fg).when(is_head, |d| d.font_weight(FontWeight::MEDIUM)).child(text),
    );

    div()
        .id(ix)
        .w_full()
        .flex()
        .items_center()
        .h(px(ROW_H))
        .px_2()
        .gap_2()
        .text_sm()
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::selection()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
        .child(graph_paint::graph_cell(graph_cell, graph_w))
        .child(desc)
        .child(
            div()
                .w(px(cols.author))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .overflow_hidden()
                .when(!author.is_empty(), |d| d.child(div().when(dim, |d| d.opacity(0.5)).child(avatar(&author, &email, 16., cx))))
                .child(div().min_w_0().truncate().text_color(muted).child(author)),
        )
        .child(div().w(px(cols.date)).flex_shrink_0().truncate().text_color(muted).child(when))
        .child(
            div()
                .w(px(cols.sha))
                .truncate()
                .flex_shrink_0()
                .font_family(theme::MONO)
                .text_xs()
                .text_color(muted)
                .child(id.to_hex_with_len(7).to_string()),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                // Right-clicking inside a multi-selection acts on all of it.
                let rows = if this.multi.len() > 1 && this.multi.contains(&ix) {
                    this.multi.clone()
                } else {
                    this.select(ix, cx);
                    vec![ix]
                };
                this.open_menu(MenuTarget::Commits(rows), ev, cx);
            }),
        )
        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| this.click_commit(ix, ev, cx)))
        .into_any_element()
}

/// A diff row whose text part is supplied by the caller (e.g. selectable text).
pub(crate) fn diff_row_with(ix: usize, line: &DiffLine, text: AnyElement) -> AnyElement {
    let bg = match line.kind {
        LineKind::Added => Some(theme::diff_added_bg()),
        LineKind::Removed => Some(theme::diff_removed_bg()),
        LineKind::Hunk => Some(theme::diff_hunk_bg()),
        _ => None,
    };
    let num = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
    let sign = match line.kind {
        LineKind::Added => "+",
        LineKind::Removed => "-",
        _ => " ",
    };
    div()
        .id(ix)
        .flex()
        .h(px(DIFF_ROW_H))
        .items_center()
        .font_family(theme::MONO)
        .text_xs()
        .whitespace_nowrap()
        .when_some(bg, |d, bg| d.bg(bg))
        .when(line.kind == LineKind::Hunk, |d| d.text_color(theme::text_muted()))
        .child(div().w(px(44.)).flex_shrink_0().pr_2().flex().justify_end().text_color(theme::text_muted()).child(num(line.old_no)))
        .child(div().w(px(44.)).flex_shrink_0().pr_2().flex().justify_end().text_color(theme::text_muted()).child(num(line.new_no)))
        .child(div().w(px(14.)).flex_shrink_0().child(sign))
        .child(div().overflow_hidden().child(text))
        .into_any_element()
}

pub(crate) fn change_color(kind: cli::ChangeKind) -> gpui::Rgba {
    use cli::ChangeKind::*;
    match kind {
        Added | Untracked => theme::change_added(),
        Deleted => theme::danger(),
        Renamed | Copied => theme::change_renamed(),
        _ => theme::change_modified(),
    }
}

impl Focusable for RepoView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RepoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Layouts are re-registered by every selectable text drawn this frame.
        self.selection.begin_frame();
        self.flush_notices(cx);
        let main = div().relative().flex().flex_col().flex_1().min_w_0().h_full().child(tour_view::anchor("main"));
        let main = match self.mode {
            Mode::Changes => main.child(self.changes_view.clone()),
            Mode::Commits => main
                .children(self.render_search_bar(cx))
                .child(self.render_commits(cx))
                .when(self.history.is_some() && self.inspector_open, |d| {
                    if self.multi.len() > 1 {
                        d.child(self.render_multi(cx).into_any_element())
                    } else {
                        d.child(self.render_detail(false, cx).into_any_element())
                    }
                }),
            Mode::Stash(i) => main.child(self.render_stash_header(i, cx)).child(self.render_detail(true, cx)),
        };

        div()
            .key_context("RepoView")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(Self::fetch))
            .on_action(cx.listener(Self::pull))
            .on_action(cx.listener(Self::push))
            .on_action(cx.listener(Self::stash))
            .on_action(cx.listener(Self::show_changes))
            .on_action(cx.listener(Self::show_commits))
            .on_action(cx.listener(Self::copy_text))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::find_commits))
            .on_action(cx.listener(Self::close_history_panel))
            .on_action(cx.listener(Self::show_reflog))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selection.clear() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(Self::on_drag_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
            .when(matches!(self.drag, Some(Drag::Column { .. } | Drag::CodeFiles { .. } | Drag::Sidebar { .. } | Drag::Terminal { .. })), |d| {
                d.cursor(CursorStyle::ResizeLeftRight)
            })
            .when(matches!(self.drag, Some(Drag::Inspector { .. })), |d| d.cursor(CursorStyle::ResizeUpDown))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .relative()
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.sidebar_visible, |d| {
                        // Drag the sidebar's right edge (its own border) to resize it.
                        d.child(self.render_sidebar(cx)).child(splitter(
                            "sidebar-resize",
                            true,
                            false,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.drag = Some(Drag::Sidebar { start_x: f32::from(ev.position.x), start_w: this.sidebar_w });
                            }),
                        ))
                    })
                    .child(main)
                    .when_some(self.render_reflog_sidebar(cx), |d, panel| {
                        d.child(splitter(
                            "reflog-resize",
                            true,
                            true,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.drag = Some(Drag::Terminal { start_x: f32::from(ev.position.x), start_w: this.terminal_w });
                            }),
                        ))
                        .child(div().w(px(self.terminal_w)).flex_shrink_0().h_full().child(panel))
                    })
                    .when_some(self.terminal.clone().filter(|_| self.terminal_open), |d, panel| {
                        d.child(splitter(
                            "terminal-resize",
                            true,
                            true,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.drag = Some(Drag::Terminal { start_x: f32::from(ev.position.x), start_w: this.terminal_w });
                            }),
                        ))
                        .child(div().w(px(self.terminal_w)).flex_shrink_0().h_full().child(panel))
                    }),
            )
            .children(self.render_context_menu(cx))
            .children(self.render_name_prompt(cx))
            .children(self.render_remote_overlays(cx))
            .children(self.render_history_panel(cx))
            .children(self.render_rebase_panel(cx))
            .children(self.render_tag_prompt(cx))
            .children(self.render_problem(cx))
    }
}

impl gpui::EventEmitter<OpenInTab> for RepoView {}

impl SelectHost for RepoView {
    fn selection(&mut self) -> &mut Selection {
        &mut self.selection
    }
}

/// Attach a vertical scrollbar to an already-built scroll container.
trait WithScrollbar {
    fn into_wrapped(self, handle: &gpui::ScrollHandle) -> AnyElement;
}

impl WithScrollbar for AnyElement {
    fn into_wrapped(self, handle: &gpui::ScrollHandle) -> AnyElement {
        div()
            .relative()
            .size_full()
            .child(self)
            .child(scrollbar::Scrollbar::vertical("info-sb", handle.clone()))
            .into_any_element()
    }
}
