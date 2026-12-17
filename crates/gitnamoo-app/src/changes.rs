//! "작업사항" screen: unstaged / staged files, working-tree diff, and commit box.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use gitnamoo_core::cli::{self, FileDiff, StatusEntry};
use gitnamoo_core::conflict;
use gitnamoo_core::stage_parts::{self, Patch, RowTarget};
use gpui::{
    App, ClickEvent, Context, CursorStyle, Entity, EventEmitter, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, svg, uniform_list,
};

actions!(gitnamoo, [SelectAllFiles]);

/// ⌘A / ⌃A select every file in the list that was last clicked.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    let c = Some("ChangesView");
    vec![gpui::KeyBinding::new(sec!("a"), SelectAllFiles, c), gpui::KeyBinding::new("ctrl-a", SelectAllFiles, c)]
}

use crate::filetree::{self, Row, RowKind};
use crate::input::{EnterPressed, TextInput};
use crate::selection::{Doc, SelectHost, Selection};
use crate::view::{DIFF_ROW_H, change_color, diff_row_with};
use crate::{icons, image_view, recent, scrollbar, theme};

#[path = "changes_amend.rs"]
mod amend;
#[path = "changes_conflict.rs"]
mod conflicts;
#[path = "changes_lines.rs"]
mod lines;
#[path = "changes_tools.rs"]
mod tools;

pub enum ChangesEvent {
    /// Number of changed paths after a status refresh.
    Count(usize),
    /// A commit was created; history must be reloaded.
    Committed,
    /// History changed for another reason (a merge or rebase was continued or
    /// aborted): reload it and show the message.
    HistoryChanged(SharedString),
    /// An operation failed: show the guidance panel.
    Problem { op: &'static str, log: String },
    /// "커밋 목록에서 보기" in 파일 이력 / 줄마다 작성자.
    GoToCommit(gitnamoo_core::ObjectId),
    /// "커밋 정보 보기": open the commit in a tab of its own.
    OpenCommit(gitnamoo_core::ObjectId),
    /// "새 탭에서 보기".
    OpenInTab(crate::code_view::CodeSpec, crate::code_view::CodeMode),
}

/// Selected files in one list. `primary` is the file whose diff is shown.
#[derive(Clone, Debug)]
struct Pick {
    staged: bool,
    paths: Vec<String>,
    primary: String,
    /// Start of a shift-click range.
    anchor: String,
}

impl Pick {
    fn single(staged: bool, path: String) -> Self {
        Self { staged, paths: vec![path.clone()], primary: path.clone(), anchor: path }
    }
    fn contains(&self, staged: bool, path: &str) -> bool {
        self.staged == staged && self.paths.iter().any(|p| p == path)
    }
}

pub struct ChangesView {
    workdir: Option<PathBuf>,
    entries: Arc<[StatusEntry]>,
    /// Indices into `entries` for each list.
    unstaged: Arc<[usize]>,
    staged: Arc<[usize]>,
    pick: Option<Pick>,
    /// Collapsed folders in tree view, prefixed `u:` / `s:` per list.
    collapsed: HashSet<String>,
    diff: Arc<FileDiff>,
    /// Set instead of `diff` when the selected file is an image.
    images: Option<Vec<image_view::Side>>,
    generation: u64,
    busy: bool,
    error: Option<SharedString>,
    title: Entity<TextInput>,
    body: Entity<TextInput>,
    left_w: f32,
    /// Height of the unstaged list; the staged list takes the rest.
    unstaged_h: f32,
    /// (pointer y, height) when the list divider drag started.
    split_drag: Option<(f32, f32)>,
    _subscriptions: Vec<Subscription>,
    /// (pointer x, width) when the panel divider drag started.
    panel_drag: Option<(f32, f32)>,
    selection: Selection,
    /// Focused when a file list is clicked, so ⌘A reaches this view.
    focus: FocusHandle,
    unstaged_scroll: UniformListScrollHandle,
    staged_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    /// Parsed patch of the shown diff when single hunks/lines may be applied.
    patch: Option<Arc<Patch>>,
    /// Hunk/line each diff row stands for.
    targets: Arc<[RowTarget]>,
    /// Diff rows picked in the gutter for "선택한 줄 준비/취소".
    picked_rows: BTreeSet<usize>,
    row_anchor: Option<usize>,
    /// The hunk whose "구간 준비/취소" (false) or "구간 버리기" (true) is under the
    /// mouse: its rows are tinted so it is clear which part the button acts on.
    pub(super) hunk_hover: Option<(usize, bool)>,
    /// "마지막 커밋 고치기" is on.
    amend: bool,
    /// The last commit is already on a remote branch.
    amend_pushed: bool,
    /// Title and description typed before amend filled in the last message.
    amend_saved: Option<(String, String)>,
    /// Operation in progress and conflicted files.
    conflicts: conflict::State,
    /// Conflict regions of the picked conflicted file, shown instead of a diff.
    conflict_doc: Option<conflicts::ConflictDoc>,
    /// 비교 / 수정 전 / 수정 후 of the picked file (변경 is drawn here).
    code: Entity<crate::code_view::CodeView>,
    /// The picked file as a code spec, while one is picked.
    code_spec: Option<crate::code_view::CodeSpec>,
    /// 파일 이력 or 줄마다 작성자, shown in place of the diff.
    file_tool: Option<crate::file_tools::FileTool>,
}

impl EventEmitter<ChangesEvent> for ChangesView {}

impl SelectHost for ChangesView {
    fn selection(&mut self) -> &mut Selection {
        &mut self.selection
    }
}

impl ChangesView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let diff_scroll = UniformListScrollHandle::new();
        let layout = recent::load_layout();
        let num = |k: &str, d: f32| layout.get(k).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
        let title = cx.new(|cx| TextInput::new("메시지 (필수)", cx));
        let body = cx.new(|cx| TextInput::new("설명 (선택) — Enter로 줄바꿈", cx).multiline(10));
        // Enter in the summary moves on to the description.
        let body_for_enter = body.clone();
        let subscriptions = vec![cx.subscribe_in(&title, window, move |_, _, _: &EnterPressed, window, cx| {
            body_for_enter.update(cx, |b, cx| b.focus(window, cx));
        })];
        let code = Self::new_code_view(cx);
        Self {
            code,
            code_spec: None,
            file_tool: None,
            workdir: None,
            entries: Arc::from([]),
            unstaged: Arc::from([]),
            staged: Arc::from([]),
            pick: None,
            collapsed: HashSet::new(),
            diff: Arc::new(FileDiff::default()),
            images: None,
            generation: 0,
            busy: false,
            error: None,
            title,
            body,
            left_w: num("changes_left", 420.0),
            unstaged_h: num("changes_unstaged_h", 220.0),
            split_drag: None,
            _subscriptions: subscriptions,
            panel_drag: None,
            selection: Selection::new(diff_scroll.clone(), DIFF_ROW_H),
            focus: cx.focus_handle(),
            unstaged_scroll: UniformListScrollHandle::new(),
            staged_scroll: UniformListScrollHandle::new(),
            diff_scroll,
            patch: None,
            targets: Arc::from([]),
            picked_rows: BTreeSet::new(),
            row_anchor: None,
            hunk_hover: None,
            amend: false,
            amend_pushed: false,
            amend_saved: None,
            conflicts: conflict::State::default(),
            conflict_doc: None,
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection.selected_text()
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection.clear() {
            cx.notify();
        }
    }

    pub fn set_workdir(&mut self, workdir: PathBuf, cx: &mut Context<Self>) {
        if self.workdir.as_ref() != Some(&workdir) {
            self.pick = None;
            self.clear_code(cx);
            self.collapsed.clear();
            self.set_diff(FileDiff::default());
        }
        self.workdir = Some(workdir);
        self.refresh(cx);
    }

    fn set_diff(&mut self, diff: FileDiff) {
        self.set_diff_with(diff, None);
    }

    /// Show `diff`; `patch` (from the same `git diff`) enables hunk and line actions.
    fn set_diff_with(&mut self, diff: FileDiff, patch: Option<Patch>) {
        self.targets = if patch.is_some() { stage_parts::row_targets(&diff).into() } else { Arc::from([]) };
        self.patch = patch.map(Arc::new);
        // A refresh that shows the same diff keeps the picked lines.
        let same = self.diff.lines.len() == diff.lines.len()
            && self.diff.lines.iter().zip(&diff.lines).all(|(a, b)| a.kind == b.kind && a.text == b.text);
        if !same || self.patch.is_none() {
            self.picked_rows.clear();
            self.row_anchor = None;
        }
        self.hunk_hover = None;
        self.conflict_doc = None;
        self.images = None;
        self.diff = Arc::new(diff);
        self.selection.set_diff(self.diff.clone());
    }

    /// Re-read `git status` in the background.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { cli::status(&workdir).map(|st| (st, conflict::state(&workdir).unwrap_or_default())) })
                .await;
            this.update(cx, |this, cx| match res {
                Ok((entries, conflicts)) => {
                    this.conflicts = conflicts;
                    this.set_entries(entries, cx)
                }
                Err(e) => {
                    this.error = Some(format!("{e:#}").into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn set_entries(&mut self, entries: Vec<StatusEntry>, cx: &mut Context<Self>) {
        let unstaged: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].unstaged.is_some()).collect();
        let staged: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].staged.is_some()).collect();
        cx.emit(ChangesEvent::Count(entries.len()));
        self.entries = entries.into();
        self.unstaged = unstaged.into();
        self.staged = staged.into();

        // Keep picked files that are still in their list; otherwise pick the first file.
        if let Some(mut pick) = self.pick.take() {
            pick.paths.retain(|p| self.entry(pick.staged, p).is_some());
            if !pick.paths.is_empty() {
                if !pick.paths.contains(&pick.primary) {
                    pick.primary = pick.paths[0].clone();
                }
                let primary = pick.primary.clone();
                let staged = pick.staged;
                self.pick = Some(pick);
                self.load_diff(staged, primary, cx);
                cx.notify();
                return;
            }
        }
        let first = self.display_order(false, cx).first().map(|&i| (false, i)).or_else(|| {
            self.display_order(true, cx).first().map(|&i| (true, i))
        });
        match first {
            Some((staged, i)) => {
                let path = self.entries[i].path.clone();
                self.pick = Some(Pick::single(staged, path.clone()));
                self.load_diff(staged, path, cx);
            }
            None => {
                self.set_diff(FileDiff::default());
                self.clear_code(cx);
            }
        }
        cx.notify();
    }

    fn entry(&self, staged: bool, path: &str) -> Option<&StatusEntry> {
        let list = if staged { &self.staged } else { &self.unstaged };
        list.iter().map(|&i| &self.entries[i]).find(|e| e.path == path)
    }

    fn list_rows(&self, staged: bool, cx: &App) -> Vec<Row> {
        let list = if staged { &self.staged } else { &self.unstaged };
        let paths: Vec<(usize, &str)> = list.iter().map(|&i| (i, self.entries[i].path.as_str())).collect();
        let prefix = if staged { "s:" } else { "u:" };
        let collapsed: HashSet<String> =
            self.collapsed.iter().filter_map(|c| c.strip_prefix(prefix)).map(str::to_string).collect();
        filetree::rows(&paths, filetree::current(cx), &collapsed)
    }

    /// Entry indices of a list in the order they are shown.
    fn display_order(&self, staged: bool, cx: &App) -> Vec<usize> {
        filetree::file_order(&self.list_rows(staged, cx))
    }

    /// Handle a click on a file row: plain, ⌘/⌃ (toggle), ⇧ (range), double (stage/unstage).
    /// Select every file in the active list (the one last clicked, else the unstaged list).
    fn select_all_files(&mut self, _: &SelectAllFiles, _: &mut Window, cx: &mut Context<Self>) {
        let staged = match &self.pick {
            Some(p) => p.staged,
            None => self.unstaged.is_empty(),
        };
        let order: Vec<String> = self.display_order(staged, cx).into_iter().map(|i| self.entries[i].path.clone()).collect();
        if order.is_empty() {
            return;
        }
        let primary = self
            .pick
            .as_ref()
            .filter(|p| p.staged == staged && order.contains(&p.primary))
            .map(|p| p.primary.clone())
            .unwrap_or_else(|| order[0].clone());
        let anchor = order[0].clone();
        let reload = self.pick.as_ref().is_none_or(|p| p.staged != staged || p.primary != primary);
        self.pick = Some(Pick { staged, paths: order, primary: primary.clone(), anchor });
        if reload {
            self.load_diff(staged, primary, cx);
        }
        cx.notify();
    }

    fn click_file(&mut self, staged: bool, path: String, ev: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if ev.click_count() >= 2 {
            let paths = match &self.pick {
                Some(p) if p.contains(staged, &path) && p.paths.len() > 1 => p.paths.clone(),
                _ => vec![path],
            };
            self.stage_paths(staged, paths, window, cx);
            return;
        }
        let m = ev.modifiers();
        let same_list = self.pick.as_ref().is_some_and(|p| p.staged == staged);
        let pick = if (m.platform || m.control) && same_list {
            let mut p = self.pick.clone().unwrap();
            if let Some(i) = p.paths.iter().position(|x| *x == path) {
                p.paths.remove(i);
                if p.paths.is_empty() {
                    Pick::single(staged, path)
                } else {
                    p.primary = p.paths.last().unwrap().clone();
                    p
                }
            } else {
                p.paths.push(path.clone());
                p.primary = path.clone();
                p.anchor = path;
                p
            }
        } else if m.shift && same_list {
            let mut p = self.pick.clone().unwrap();
            let order: Vec<String> =
                self.display_order(staged, cx).into_iter().map(|i| self.entries[i].path.clone()).collect();
            let a = order.iter().position(|x| *x == p.anchor);
            let b = order.iter().position(|x| *x == path);
            if let (Some(a), Some(b)) = (a, b) {
                p.paths = order[a.min(b)..=a.max(b)].to_vec();
            } else {
                p.paths = vec![path.clone()];
            }
            p.primary = path;
            p
        } else {
            Pick::single(staged, path)
        };
        let primary = pick.primary.clone();
        self.pick = Some(pick);
        self.picked_rows.clear();
        self.diff_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.load_diff(staged, primary, cx);
        cx.notify();
    }

    fn load_diff(&mut self, staged: bool, path: String, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        self.sync_code(staged, &path, cx);
        let untracked = !staged && self.entry(false, &path).is_some_and(|e| e.unstaged == Some(cli::ChangeKind::Untracked));
        let unmerged = !staged && self.entry(false, &path).is_some_and(|e| e.unstaged == Some(cli::ChangeKind::Unmerged));
        self.generation += 1;
        let generation = self.generation;
        if unmerged {
            self.load_conflict(path, generation, cx);
            return;
        }
        if let Some(format) = image_view::format_for(&path) {
            // Image: show the previous version next to the new one.
            cx.spawn(async move |this, cx| {
                let sides = cx
                    .background_executor()
                    .spawn(async move {
                        use image_view::{missing, side};
                        let err = |e: anyhow::Error| format!("{e:#}");
                        let (old_title, new_title) = if staged { ("마지막 커밋", "준비됨") } else { ("준비/커밋된 버전", "작업 폴더") };
                        let old = if untracked {
                            missing(old_title, "새 파일입니다")
                        } else if staged {
                            side(old_title, format, cli::file_at_head(&workdir, &path).map_err(err))
                        } else {
                            side(old_title, format, cli::file_in_index(&workdir, &path).map_err(err))
                        };
                        let new = if staged {
                            side(new_title, format, cli::file_in_index(&workdir, &path).map_err(err))
                        } else if workdir.join(&path).exists() {
                            side(new_title, format, std::fs::read(workdir.join(&path)).map_err(|e| e.to_string()))
                        } else {
                            missing(new_title, "삭제된 파일입니다")
                        };
                        vec![old, new]
                    })
                    .await;
                this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.set_diff(FileDiff::default());
                        this.images = Some(sides);
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if untracked {
                        cli::working_diff(&workdir, &path, staged, untracked).map(|d| (d, None))
                    } else {
                        stage_parts::load(&workdir, &path, staged)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    match res {
                        Ok((d, patch)) => this.set_diff_with(d, patch),
                        Err(e) => this.error = Some(format!("{e:#}").into()),
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Run a git operation, then refresh status (and history if it was a commit).
    fn run(
        &mut self,
        op: impl FnOnce(&std::path::Path) -> Result<()> + Send + 'static,
        committed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workdir) = self.workdir.clone() else { return };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { op(&workdir) }).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(()) => {
                        if committed {
                            let (title, body) = (this.title.clone(), this.body.clone());
                            window_handle
                                .update(cx, |_, window, cx| {
                                    title.update(cx, |i, cx| i.reset(window, cx));
                                    body.update(cx, |i, cx| i.reset(window, cx));
                                })
                                .ok();
                            this.amend = false;
                            this.amend_saved = None;
                            cx.emit(ChangesEvent::Committed);
                        }
                    }
                    Err(e) => {
                        let log = format!("{e:#}");
                        let op = if committed { "커밋" } else { "준비" };
                        this.error = Some(gitnamoo_core::guide::explain(op, &log).title.into());
                        cx.emit(ChangesEvent::Problem { op, log });
                    }
                }
                this.refresh(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Stage (from the unstaged list) or unstage (from the staged list) `paths`.
    /// "버리기": ask, then throw away the unstaged changes under `paths`.
    fn confirm_discard(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || self.busy {
            return;
        }
        let untracked = self
            .entries
            .iter()
            .any(|e| e.unstaged == Some(cli::ChangeKind::Untracked) && paths.iter().any(|p| e.path == *p || e.path.starts_with(&format!("{}/", p.trim_end_matches('/')))));
        let title = match paths.as_slice() {
            [one] => format!("'{one}'의 변경을 버릴까요?"),
            many => format!("선택한 {}개 항목의 변경을 버릴까요?", many.len()),
        };
        let detail = if untracked {
            "준비 안 된 변경이 마지막으로 준비하거나 커밋한 상태로 돌아가고, 새로 만든 파일은 지워집니다. 되돌릴 수 없습니다."
        } else {
            "준비 안 된 변경이 마지막으로 준비하거나 커밋한 상태로 돌아갑니다. 되돌릴 수 없습니다."
        };
        let answer = window.prompt(gpui::PromptLevel::Warning, &title, Some(detail), &["버리기", "취소"], cx);
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            window_handle
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.pick = None;
                        this.run(move |wd| cli::discard(wd, &paths), false, window, cx);
                    })
                    .ok();
                })
                .ok();
        })
        .detach();
    }

    fn stage_paths(&mut self, staged: bool, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if staged {
            self.run(move |wd| cli::unstage(wd, &paths), false, window, cx);
        } else {
            self.run(move |wd| cli::stage(wd, &paths), false, window, cx);
        }
    }

    /// Commit staged files. Only triggered by clicking the button.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let summary = self.title.read(cx).text().trim().to_string();
        let body = self.body.read(cx).text().trim_end().to_string();
        let message = if body.trim().is_empty() { summary.clone() } else { format!("{summary}\n\n{body}") };
        if self.staged.is_empty() && !self.amend {
            self.error = Some("준비된 파일이 없습니다".into());
            cx.notify();
            return;
        }
        if summary.is_empty() {
            self.error = Some("커밋 메시지를 입력해주세요".into());
            let input = self.title.clone();
            input.update(cx, |i, cx| i.focus(window, cx));
            cx.notify();
            return;
        }
        if self.amend {
            self.run(move |wd| stage_parts::commit_amend(wd, &message), true, window, cx);
        } else {
            self.run(move |wd| cli::commit(wd, &message), true, window, cx);
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((start_y, start_h)) = self.split_drag {
            if !ev.dragging() {
                self.end_drags(cx);
                return;
            }
            let max = (f32::from(window.viewport_size().height) - 360.0).max(80.0);
            self.unstaged_h = (start_h + f32::from(ev.position.y) - start_y).clamp(60.0, max);
            cx.notify();
        } else if let Some((start_x, start_w)) = self.panel_drag {
            if !ev.dragging() {
                self.end_drags(cx);
                return;
            }
            self.left_w = (start_w + f32::from(ev.position.x) - start_x).clamp(240.0, 900.0);
            cx.notify();
        } else if self.selection.drag_to(ev.position) {
            cx.notify();
        }
    }

    fn end_drags(&mut self, cx: &mut Context<Self>) {
        if self.panel_drag.take().is_some() || self.split_drag.take().is_some() {
            recent::save_layout(&[
                ("changes_left", self.left_w.to_string()),
                ("changes_unstaged_h", self.unstaged_h.to_string()),
            ]);
            cx.notify();
        }
        self.selection.end_drag();
    }

    fn file_list(&self, staged: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Arc<[Row]> = self.list_rows(staged, cx).into();
        let entries = self.entries.clone();
        let pick = self.pick.clone();
        let busy = self.busy;
        let list_id: SharedString = if staged { "staged".into() } else { "unstaged".into() };
        let title = if staged { "준비됨" } else { "준비 안 됨" };
        let count = if staged { self.staged.len() } else { self.unstaged.len() };
        let picked: Vec<String> = pick.as_ref().filter(|p| p.staged == staged).map(|p| p.paths.clone()).unwrap_or_default();

        let header = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .h(px(HEAD_H))
            .pl(px(ROW_PAD))
            .pr(px(8.))
            .bg(theme::sidebar_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(6.))
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_color(theme::text_muted()).child(title))
                    .child(div().text_color(theme::text_dim()).child(count.to_string())),
            )
            .when(picked.len() > 1 && !staged, |d| {
                let paths = picked.clone();
                d.child(danger_button(
                    SharedString::from(format!("{list_id}-picked-discard")),
                    format!("선택 항목 버리기 ({})", picked.len()),
                    busy,
                    cx.listener(move |this, _, window, cx| this.confirm_discard(paths.clone(), window, cx)),
                )
                .tooltip(|_, cx| {
                    crate::view::tooltip(
                        "선택한 파일들의 준비 안 된 변경을 버리고 마지막으로 준비하거나 커밋한 상태로 되돌립니다. 되돌릴 수 없습니다.",
                        cx,
                    )
                }))
            })
            .when(picked.len() > 1, |d| {
                let label: SharedString =
                    format!("{} ({})", if staged { "선택 항목 취소" } else { "선택 항목 준비" }, picked.len()).into();
                let paths = picked.clone();
                d.child(accent_button(
                    SharedString::from(format!("{list_id}-picked")),
                    label,
                    busy,
                    cx.listener(move |this, _, window, cx| this.stage_paths(staged, paths.clone(), window, cx)),
                )
                .tooltip(move |_, cx| {
                    crate::view::tooltip(
                        if staged {
                            "선택한 파일들을 준비됨에서 빼서 준비 안 됨으로 돌립니다. 파일 내용은 그대로입니다."
                        } else {
                            "선택한 파일들의 변경을 준비됨으로 올려 다음 커밋에 넣습니다."
                        },
                        cx,
                    )
                }))
            })
            .when(count > 0, |d| {
                d.child(small_button(
                    SharedString::from(format!("{list_id}-all")),
                    if staged { "모두 취소" } else { "모두 준비" },
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        if staged {
                            this.run(cli::unstage_all, false, window, cx);
                        } else {
                            this.run(cli::stage_all, false, window, cx);
                        }
                    }),
                )
                .tooltip(move |_, cx| {
                    crate::view::tooltip(
                        if staged {
                            "준비됨의 모든 파일을 준비 안 됨으로 돌립니다. 파일 내용은 그대로입니다."
                        } else {
                            "준비 안 됨의 모든 변경을 준비됨으로 올려 다음 커밋에 넣습니다."
                        },
                        cx,
                    )
                }))
            })
            .when(!staged, |d| d.child(filetree::toggle("fv-changes", cx)));

        let scroll = if staged { &self.staged_scroll } else { &self.unstaged_scroll };
        let list = uniform_list(
            list_id.clone(),
            rows.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _w, cx| {
                range
                    .map(|row| {
                        let r = &rows[row];
                        let indent = px(ROW_PAD - 2. + 16. * r.depth as f32);
                        let group = SharedString::from(format!("{}-{row}", if staged { "s" } else { "u" }));
                        let base = div()
                            .id(row)
                            .group(group.clone())
                            .w_full()
                            .h(px(ROW_H))
                            .pl(indent)
                            .pr(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(13.))
                            // A 2px left rule, coloured only on the focused file, so the
                            // focused row's text doesn't shift.
                            .border_l_2()
                            .border_color(gpui::transparent_black())
                            .cursor_pointer();
                        match &r.kind {
                            RowKind::Dir { path, name, collapsed } => {
                                let key = format!("{}{path}", if staged { "s:" } else { "u:" });
                                let dir = path.clone();
                                base.hover(|s| s.bg(theme::hover()))
                                    .child(
                                        svg()
                                            .path(if *collapsed { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN })
                                            .size(px(10.))
                                            .mx(px(2.))
                                            .flex_shrink_0()
                                            .text_color(theme::text_dim()),
                                    )
                                    .child(svg().path(icons::FOLDER).size(px(14.)).flex_shrink_0().text_color(theme::text_muted()))
                                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                    .when(!staged, |d| {
                                        let dir = dir.clone();
                                        d.child(hover_discard(
                                            group.clone(),
                                            SharedString::from(format!("dirdiscard-{row}")),
                                            "이 폴더 안의 준비 안 된 변경을 모두 버리고 마지막으로 준비하거나 커밋한 상태로 되돌립니다. 새 파일은 지워지며 되돌릴 수 없습니다.",
                                            false,
                                            busy,
                                            cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.confirm_discard(vec![dir.clone()], window, cx);
                                            }),
                                        ))
                                    })
                                    .child(hover_button(
                                        group,
                                        SharedString::from(format!("dirbtn-{staged}-{row}")),
                                        if staged { "취소" } else { "준비" },
                                        if staged {
                                            "이 폴더의 변경을 준비됨에서 빼서 준비 안 됨으로 돌립니다. 파일 내용은 그대로입니다."
                                        } else {
                                            "이 폴더 안의 변경을 모두 준비됨으로 올려 다음 커밋에 넣습니다."
                                        },
                                        false,
                                        busy,
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.stage_paths(staged, vec![dir.clone()], window, cx);
                                        }),
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.collapsed.remove(&key) {
                                            this.collapsed.insert(key.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }
                            RowKind::File { ix, name } => {
                                let e = &entries[*ix];
                                let kind = if staged { e.staged } else { e.unstaged }.unwrap_or(cli::ChangeKind::Modified);
                                let path = e.path.clone();
                                let is_sel = pick.as_ref().is_some_and(|p| p.contains(staged, &path));
                                let is_primary = is_sel && pick.as_ref().is_some_and(|p| p.primary == path);
                                let p_click = path.clone();
                                let p_btn = path.clone();
                                let p_discard = path.clone();
                                base.when(is_sel, |d| d.bg(theme::selection()))
                                    .when(!is_sel, |d| d.hover(|s| s.bg(theme::hover())))
                                    .when(is_primary, |d| d.border_color(theme::accent()))
                                    .child(
                                        div()
                                            .w(px(14.))
                                            .text_center()
                                            .flex_shrink_0()
                                            .font_family(theme::MONO)
                                            .text_xs()
                                            .text_color(change_color(kind))
                                            .child(kind.letter()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis_start()
                                            .child(name.clone()),
                                    )
                                    .when(!staged, |d| {
                                        d.child(hover_discard(
                                            group.clone(),
                                            SharedString::from(format!("discard-{row}")),
                                            "이 파일의 준비 안 된 변경을 버리고 마지막으로 준비하거나 커밋한 상태로 되돌립니다. 새 파일은 지워지며 되돌릴 수 없습니다.",
                                            is_primary,
                                            busy,
                                            cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.confirm_discard(vec![p_discard.clone()], window, cx);
                                            }),
                                        ))
                                    })
                                    .child(hover_button(
                                        group,
                                        SharedString::from(format!("btn-{staged}-{row}")),
                                        if staged { "취소" } else { "준비" },
                                        if staged {
                                            "이 파일을 준비됨에서 빼서 준비 안 됨으로 돌립니다. 파일 내용은 그대로입니다."
                                        } else {
                                            "이 파일의 변경을 준비됨으로 올려 다음 커밋에 넣습니다."
                                        },
                                        is_primary,
                                        busy,
                                        cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.stage_paths(staged, vec![p_btn.clone()], window, cx);
                                        }),
                                    ))
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                        this.click_file(staged, p_click.clone(), ev, window, cx)
                                    }))
                                    .into_any_element()
                            }
                        }
                    })
                    .collect()
            }),
        )
        .track_scroll(scroll)
        .flex_1();
        let list = scrollbar::with_vertical(if staged { "staged-sb" } else { "unstaged-sb" }, list, scrollbar::base(scroll));

        div().flex().flex_col().size_full().child(header).child(list)
    }
}

/// A row button that appears on hover (or always, when `visible`).
fn hover_button(
    group: SharedString,
    id: SharedString,
    label: &'static str,
    tip: &'static str,
    visible: bool,
    busy: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .invisible()
        .when(visible, |d| d.visible())
        .group_hover(group, |s| s.visible())
        .child(small_button(id, label, busy, on_click).tooltip(move |_, cx| crate::view::tooltip(tip, cx)))
}

/// "버리기" on an unstaged row: shown on hover (or when the row is focused), in the danger colour.
fn hover_discard(
    group: SharedString,
    id: SharedString,
    tip: &'static str,
    visible: bool,
    busy: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .invisible()
        .when(visible, |d| d.visible())
        .group_hover(group, |s| s.visible())
        .child(danger_button(id, "버리기", busy, on_click).tooltip(move |_, cx| crate::view::tooltip(tip, cx)))
}

/// `small_button` with danger-coloured text (for actions that throw work away).
pub fn danger_button(
    id: SharedString,
    label: impl Into<SharedString>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    small_button(id, label, disabled, on_click).text_color(theme::danger())
}

pub fn small_button(
    id: SharedString,
    label: impl Into<SharedString>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(22.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(5.))
        .text_size(px(12.))
        .text_color(theme::text_soft())
        .bg(theme::bg())
        .border_1()
        .border_color(theme::border())
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::hover())).active(|s| s.bg(theme::selection())).on_click(on_click)
        })
        .child(label.into())
}

fn accent_button(
    id: SharedString,
    label: SharedString,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(22.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(5.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::on_accent())
        .bg(theme::accent())
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)).on_click(on_click))
        .child(label)
}

/// Work-tree layout: list headers and the diff header share one height, and
/// file rows keep their status letter under the header's title.
const HEAD_H: f32 = 34.0;
const ROW_H: f32 = 26.0;
const ROW_PAD: f32 = 12.0;

impl Render for ChangesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selection.begin_frame();
        let can_commit = (!self.staged.is_empty() || self.amend) && !self.busy;
        let commit_button = div()
            .id("commit-btn")
            .flex_shrink_0()
            .h(px(32.))
            .px_4()
            .flex()
            .items_center()
            .rounded_md()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::on_accent())
            .bg(theme::accent())
            .when(!can_commit, |d| d.opacity(0.4))
            .when(can_commit, |d| {
                d.cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx)))
            })
            .child(if self.amend { format!("커밋 고치기 ({})", self.staged.len()) } else { format!("커밋 ({})", self.staged.len()) });
        let commit_box = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::sidebar_bg())
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(self.title.clone()).child(self.body.clone()))
                    .child(commit_button),
            )
            .child(self.amend_row(cx))
            .when_some(self.error.clone(), |d, e| d.child(div().truncate().text_xs().text_color(theme::danger()).child(e)));

        let left = div()
            .flex()
            .flex_col()
            .w(px(self.left_w))
            .flex_shrink_0()
            .h_full()
            .child(div().h(px(self.unstaged_h)).flex_shrink_0().child(self.file_list(false, cx)))
            .child(
                crate::view::splitter(
                    "list-split",
                    false,
                    true,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.split_drag = Some((f32::from(ev.position.y), this.unstaged_h));
                    }),
                ),
            )
            .child(div().flex_1().min_h(px(60.)).child(self.file_list(true, cx)))
            .child(commit_box);

        let divider = crate::view::splitter(
            "changes-divider",
            true,
            true,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.panel_drag = Some((f32::from(ev.position.x), this.left_w));
            }),
        );

        let diff = self.diff.clone();
        let showing_code = self.showing_code(cx);
        let tool = self.render_file_tool();
        // This screen's own diff (변경), conflict or image view.
        let plain = !self.entries.is_empty() && self.file_tool.is_none() && !showing_code;
        // A file tool has its own title bar with a close button.
        let header = self.pick.as_ref().filter(|_| tool.is_none()).map(|p| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.))
                .h(px(HEAD_H))
                .px(px(14.))
                .border_b_1()
                .border_color(theme::border())
                .bg(theme::sidebar_bg())
                .text_xs()
                .children(self.header_modes(cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_1()
                        .min_w_0()
                        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(p.primary.clone()))
                        .child(div().flex_shrink_0().text_color(theme::text_muted()).child(crate::code_view::work_label(p.staged)))
                        .when(p.paths.len() > 1, |d| {
                            d.child(div().flex_shrink_0().text_color(theme::text_muted()).child(format!("· {}개 선택됨", p.paths.len())))
                        }),
                )
                .when(gitnamoo_core::history::diff_is_lfs_pointer(&diff), |d| d.child(crate::code_view::lfs_badge()))
                .when(!showing_code, |d| d.children(self.picked_lines_actions(cx)))
                .children(self.header_tools(cx))
        });
        let empty = self.entries.is_empty();
        // The longest line sets how far the diff scrolls sideways.
        let longest = diff.lines.iter().enumerate().max_by_key(|(_, l)| l.text.len()).map(|(i, _)| i);
        let diff_list = uniform_list(
            "work-diff",
            diff.lines.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                let visible = {
                    let st = this.diff_scroll.0.borrow();
                    (-f32::from(st.base_handle.offset().x), f32::from(st.base_handle.bounds().size.width))
                };
                range
                    .map(|ix| {
                        let line = &diff.lines[ix];
                        let text = this.selection.text(Doc::Diff, ix as u32, line.text.to_string(), cx);
                        let row = diff_row_with(ix, line, text);
                        this.with_line_actions(ix, line, row, visible, cx)
                    })
                    .collect()
            }),
        )
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(longest)
        .track_scroll(&self.diff_scroll)
        .flex_1();

        let right = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .children(header)
            .when_some(tool, |d, tool| d.child(tool))
            .when(self.file_tool.is_none() && !empty && showing_code, |d| {
                d.child(div().flex().flex_col().flex_1().min_h_0().child(self.code.clone()))
            })
            .when(empty, |d| {
                d.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_muted())
                        .child("변경 사항이 없습니다"),
                )
            })
            .when(plain && self.conflict_doc.is_some(), |d| d.child(self.conflict_view(cx)))
            .when(plain && self.images.is_none() && self.conflict_doc.is_none(), |d| {
                let handle = scrollbar::base(&self.diff_scroll);
                d.child(
                    scrollbar::with_vertical("work-diff-sb", diff_list, handle.clone())
                        .child(scrollbar::Scrollbar::horizontal("work-diff-hsb", handle)),
                )
            })
            .when_some(self.images.as_ref().filter(|_| plain), |d, sides| d.child(image_view::preview(sides)));

        div()
            .key_context("ChangesView")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_all_files))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selection.clear() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drags(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drags(cx)))
            .when(self.panel_drag.is_some(), |d| d.cursor(CursorStyle::ResizeLeftRight))
            .when(self.split_drag.is_some(), |d| d.cursor(CursorStyle::ResizeUpDown))
            .flex()
            .flex_col()
            .size_full()
            .children(self.conflict_band(cx))
            .child(div().flex().flex_1().min_h_0().w_full().child(left).child(divider).child(right))
    }
}
