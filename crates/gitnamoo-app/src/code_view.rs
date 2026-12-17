//! One changed file of a commit, shown as: unified diff, side-by-side
//! comparison, the file before, the file after, or the file as it is now.
//! Used inside the commit inspector and as its own workspace tab.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gitnamoo_core::ObjectId;
use gitnamoo_core::cli::{self, ChangeKind, DiffLine, FileChange, FileDiff, LineKind, SplitRow};
use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, ListHorizontalSizingBehavior, MouseButton, MouseMoveEvent, ParentElement, Render,
    ScrollEvent, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, actions, div, prelude::*, px, relative, uniform_list,
};

actions!(code_view, [SelectAllCode, CopyCode, CloseFileTool]);

/// ⌘A / ⌃A select the whole visible file; ⌘C copies the selection.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    let c = Some("CodeView");
    vec![
        KeyBinding::new(sec!("a"), SelectAllCode, c),
        KeyBinding::new("ctrl-a", SelectAllCode, c),
        KeyBinding::new(sec!("c"), CopyCode, c),
        KeyBinding::new("escape", CloseFileTool, c),
    ]
}

/// Approximate width of one Menlo glyph at `text_xs`, for the comparison's
/// horizontal scroll limit.
const CHAR_W: f32 = 7.3;
const NUM_W: f32 = 48.0;

use crate::selection::{Doc, SelectHost, Selection};
use crate::view::DIFF_ROW_H;
use crate::{image_view, recent, scrollbar, theme};

/// Files larger than this are not loaded in the before/after/current views.
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CodeMode {
    Diff,
    Split,
    Before,
    After,
    Current,
}

impl CodeMode {
    const ALL: [CodeMode; 5] = [CodeMode::Diff, CodeMode::Split, CodeMode::Before, CodeMode::After, CodeMode::Current];

    fn icon(self) -> &'static str {
        match self {
            CodeMode::Diff => crate::icons::MODE_DIFF,
            CodeMode::Split => crate::icons::MODE_SPLIT,
            CodeMode::Before => crate::icons::MODE_BEFORE,
            CodeMode::After => crate::icons::MODE_AFTER,
            CodeMode::Current => crate::icons::MODE_CURRENT,
        }
    }

    /// Tooltip: the name and what it shows.
    fn tip(self) -> &'static str {
        match self {
            CodeMode::Diff => "변경: 바뀐 줄만 위아래로",
            CodeMode::Split => "비교: 수정 전과 후를 양옆으로",
            CodeMode::Before => "수정 전: 바뀌기 전 파일 전체",
            CodeMode::After => "수정 후: 바뀐 뒤 파일 전체",
            CodeMode::Current => "현재 파일: 지금 작업 폴더의 파일",
        }
    }

    fn key(self) -> &'static str {
        match self {
            CodeMode::Diff => "diff",
            CodeMode::Split => "split",
            CodeMode::Before => "before",
            CodeMode::After => "after",
            CodeMode::Current => "current",
        }
    }

    fn from_key(k: &str) -> Self {
        Self::ALL.into_iter().find(|m| m.key() == k).unwrap_or(CodeMode::Diff)
    }
}

/// Which file of which commit to show, or (`work`) a change in the working folder.
#[derive(Clone, Debug)]
pub struct CodeSpec {
    pub workdir: PathBuf,
    pub commit: ObjectId,
    pub parent: Option<ObjectId>,
    pub file: FileChange,
    /// `Some(staged)`: a 작업사항 change, HEAD → index (staged) or index → working
    /// folder (not staged). `commit` and `parent` are unused then.
    pub work: Option<bool>,
}

impl CodeSpec {
    /// A change in the working folder (`kind` Untracked for a new, unstaged file).
    pub fn work(workdir: PathBuf, file: FileChange, staged: bool) -> Self {
        let none = ObjectId::from_hex(&[b'0'; 40]).expect("zero id");
        Self { workdir, commit: none, parent: None, file, work: Some(staged) }
    }

    pub fn title(&self) -> String {
        let name = self.file.path.rsplit('/').next().unwrap_or(&self.file.path);
        match self.work {
            Some(staged) => format!("{name} ({})", work_label(staged)),
            None => format!("{name} @ {}", self.commit.to_hex_with_len(7)),
        }
    }

    /// The path line of the header (standalone tabs also name the commit).
    fn header_text(&self, standalone: bool) -> String {
        match self.work {
            Some(staged) if standalone => format!("{} · {}", self.file.path, work_label(staged)),
            None if standalone => format!("{} · {}", self.file.path, self.commit.to_hex_with_len(7)),
            _ => self.file.path.clone(),
        }
    }

    /// 줄마다 작성자 makes sense: the file has a committed version to blame.
    pub fn can_blame(&self) -> bool {
        match self.work {
            Some(_) => !matches!(self.file.kind, ChangeKind::Untracked | ChangeKind::Added),
            None => self.file.kind != ChangeKind::Deleted,
        }
    }
}

pub fn work_label(staged: bool) -> &'static str {
    if staged { "준비됨" } else { "작업 폴더" }
}

/// Parse `<repo> <commit> <file> [mode]` for `gitnamoo --code`.
pub fn spec_from_args(args: &[String]) -> anyhow::Result<(CodeSpec, CodeMode)> {
    let [repo, rev, path, rest @ ..] = args else { anyhow::bail!("사용법: --code <저장소> <커밋> <파일> [diff|split|before|after|current]") };
    let r = gitnamoo_core::Repo::open(repo)?;
    let workdir = r.workdir().to_path_buf();
    let out = cli::no_window(&mut std::process::Command::new("git"))
        .current_dir(&workdir)
        .args(["rev-parse", &format!("{rev}^{{commit}}")])
        .output()?;
    let commit = ObjectId::from_hex(String::from_utf8_lossy(&out.stdout).trim().as_bytes())?;
    let parent = r.detail(commit)?.parents.first().copied();
    let file = cli::commit_files(&workdir, commit, parent)?
        .into_iter()
        .find(|f| f.path == *path)
        .unwrap_or(FileChange { kind: ChangeKind::Modified, path: path.clone(), old_path: None });
    let mode = rest.first().map_or(CodeMode::Diff, |m| CodeMode::from_key(m));
    Ok((CodeSpec { workdir, commit, parent, file, work: None }, mode))
}

/// Ask the workspace to open this file in a tab of its own.
pub struct OpenInTab(pub CodeSpec, pub CodeMode);

/// "커밋 목록에서 보기" in a code tab's 파일 이력 / 줄마다 작성자: show the
/// commit in the repository tab of `.0`.
pub struct GoToCommit(pub PathBuf, pub ObjectId);

/// "파일 이력" / "줄마다 작성자" in the header: show it in place.
pub enum ShowFileTool {
    History(String),
    /// Blame at a commit, or (`None`) the working folder's version.
    Blame(String, Option<ObjectId>),
}

/// Background colour of a line in a whole-file view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    None,
    /// Removed or changed by the commit (수정 전).
    Removed,
    /// Added or changed by the commit (수정 후 / 현재 파일).
    Added,
    /// Changed after the commit (현재 파일 only).
    Later,
}

/// The view mode is one app-wide setting: every inspector and code tab uses it.
pub(crate) struct ModeSetting(CodeMode);
impl gpui::Global for ModeSetting {}

pub fn init(cx: &mut App) {
    let mode = recent::load_layout().get("code_mode").map_or(CodeMode::Diff, |k| CodeMode::from_key(k));
    cx.set_global(ModeSetting(mode));
}

pub fn global_mode(cx: &App) -> CodeMode {
    cx.try_global::<ModeSetting>().map_or(CodeMode::Diff, |m| m.0)
}

pub fn set_global_mode(mode: CodeMode, cx: &mut App) {
    cx.set_global(ModeSetting(mode));
    recent::save_layout(&[("code_mode", mode.key().to_string())]);
}

/// Loaded content for the current mode.
enum Body {
    Loading,
    /// Diff lines, or a whole file with per-line marks.
    Lines(Arc<FileDiff>, Option<Arc<[Mark]>>),
    Split(Arc<Vec<SplitRow>>),
    /// Image file: previews side by side.
    Images(Vec<image_view::Side>),
    Message(SharedString),
}

pub struct CodeView {
    spec: Option<CodeSpec>,
    mode: CodeMode,
    /// Shown as its own tab (larger header, no "open in tab" button).
    standalone: bool,
    body: Body,
    diff: Option<Arc<FileDiff>>,
    generation: u64,
    scroll: UniformListScrollHandle,
    selection: Selection,
    focus: FocusHandle,
    /// Shared horizontal offset of both comparison columns.
    split_x: f32,
    /// The file is a Git LFS pointer (its real content lives in LFS storage).
    lfs: bool,
    /// Show "파일 이력" and "줄마다 작성자" next to the path (the inspector's code view).
    file_tools: bool,
    /// Draw the header (off when the parent draws its own, as 작업사항 does).
    toolbar: bool,
    /// A code tab's own 파일 이력 / 줄마다 작성자 (the inspector's are its parent's).
    tool: Option<crate::file_tools::FileTool>,
}

impl EventEmitter<OpenInTab> for CodeView {}
impl EventEmitter<ShowFileTool> for CodeView {}
impl EventEmitter<GoToCommit> for CodeView {}
impl EventEmitter<crate::commit_tab::OpenCommit> for CodeView {}

impl SelectHost for CodeView {
    fn selection(&mut self) -> &mut Selection {
        &mut self.selection
    }
}

impl CodeView {
    pub fn new(standalone: bool, cx: &mut Context<Self>) -> Self {
        let scroll = UniformListScrollHandle::new();
        let mode = global_mode(cx);
        // Follow mode changes made in any other code view.
        cx.observe_global::<ModeSetting>(|this, cx| {
            let mode = global_mode(cx);
            if mode != this.mode {
                this.mode = mode;
                this.load(cx);
            }
        })
        .detach();
        Self {
            spec: None,
            mode,
            standalone,
            body: Body::Message("".into()),
            diff: None,
            generation: 0,
            selection: Selection::new(scroll.clone(), DIFF_ROW_H),
            scroll,
            focus: cx.focus_handle(),
            split_x: 0.0,
            lfs: false,
            file_tools: false,
            toolbar: true,
            tool: None,
        }
    }

    /// 파일 이력 / 줄마다 작성자: a code tab shows it itself, the inspector's
    /// code view asks its parent.
    fn file_tool(&mut self, req: ShowFileTool, cx: &mut Context<Self>) {
        use crate::file_tools::{BlameView, FileHistoryView, FileTool, FileToolEvent};
        if !self.standalone {
            cx.emit(req);
            return;
        }
        let Some(workdir) = self.spec.as_ref().map(|s| s.workdir.clone()) else { return };
        let wd = workdir.clone();
        let on_event = move |this: &mut Self, ev: &FileToolEvent, cx: &mut Context<Self>| match ev {
            FileToolEvent::Close => {
                this.tool = None;
                cx.notify();
            }
            FileToolEvent::GoTo(id) => cx.emit(GoToCommit(wd.clone(), *id)),
            FileToolEvent::OpenCommit(id) => cx.emit(crate::commit_tab::OpenCommit(wd.clone(), *id)),
        };
        self.tool = Some(match req {
            ShowFileTool::History(path) => {
                let view = cx.new(|cx| FileHistoryView::new(workdir, path, cx));
                let sub = cx.subscribe(&view, move |this, _, ev, cx| on_event(this, ev, cx));
                FileTool::History { view, _sub: sub }
            }
            ShowFileTool::Blame(path, rev) => {
                let view = cx.new(|cx| BlameView::new(workdir, path, rev, cx));
                let sub = cx.subscribe(&view, move |this, _, ev, cx| on_event(this, ev, cx));
                FileTool::Blame { view, _sub: sub }
            }
        });
        cx.notify();
    }

    fn close_file_tool(&mut self, _: &CloseFileTool, _: &mut Window, cx: &mut Context<Self>) {
        if self.tool.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    pub fn with_file_tools(mut self) -> Self {
        self.file_tools = true;
        self
    }

    pub fn without_toolbar(mut self) -> Self {
        self.toolbar = false;
        self
    }

    pub fn with_spec(mut self, spec: CodeSpec, mode: CodeMode, cx: &mut Context<Self>) -> Self {
        if mode != global_mode(cx) {
            set_global_mode(mode, cx);
        }
        self.mode = mode;
        self.set_spec(Some(spec), cx);
        self
    }

    pub fn spec(&self) -> Option<&CodeSpec> {
        self.spec.as_ref()
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection.selected_text()
    }

    pub fn set_spec(&mut self, spec: Option<CodeSpec>, cx: &mut Context<Self>) {
        self.spec = spec;
        self.diff = None;
        self.load(cx);
    }

    fn set_mode(&mut self, mode: CodeMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        set_global_mode(mode, cx);
        self.load(cx);
    }

    fn show(&mut self, body: Body) {
        match &body {
            Body::Lines(d, _) => self.selection.set_diff(d.clone()),
            Body::Split(rows) => {
                let side = |left: bool| -> Arc<[Box<str>]> {
                    rows.iter()
                        .map(|r| match r {
                            SplitRow::Hunk(t) if left => t.clone(),
                            SplitRow::Hunk(_) => "".into(),
                            SplitRow::Lines { left: l, right: r } => {
                                let s = if left { l } else { r };
                                s.as_ref().map(|s| s.1.clone()).unwrap_or_else(|| "".into())
                            }
                        })
                        .collect()
                };
                self.selection.set_docs([(Doc::SplitLeft, side(true)), (Doc::SplitRight, side(false))]);
            }
            _ => self.selection.set_docs([]),
        }
        // Whole-file views open at the first coloured line.
        let first_mark = match &body {
            Body::Lines(_, Some(marks)) => marks.iter().position(|m| *m != Mark::None),
            _ => None,
        };
        self.body = body;
        self.split_x = 0.0;
        match first_mark {
            Some(ix) => self.scroll.scroll_to_item_strict(ix, ScrollStrategy::Center),
            None => self.scroll.scroll_to_item(0, ScrollStrategy::Top),
        }
    }

    fn select_all(&mut self, _: &SelectAllCode, _: &mut Window, cx: &mut Context<Self>) {
        let fallback = if matches!(self.body, Body::Split(_)) { Doc::SplitRight } else { Doc::Diff };
        self.selection.select_all(fallback);
        cx.notify();
    }

    fn copy(&mut self, _: &CopyCode, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.selection.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
        }
    }

    /// Horizontal wheel/trackpad movement scrolls both comparison columns together.
    fn on_split_scroll(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dx = f32::from(ev.delta.pixel_delta(window.line_height()).x);
        if dx == 0.0 {
            return;
        }
        let Body::Split(rows) = &self.body else { return };
        let longest = rows
            .iter()
            .filter_map(|r| match r {
                SplitRow::Lines { left, right } => Some(
                    left.as_ref().map_or(0, |s| s.1.chars().count()).max(right.as_ref().map_or(0, |s| s.1.chars().count())),
                ),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let max = (longest as f32 * CHAR_W - 200.0).max(0.0);
        self.split_x = (self.split_x - dx).clamp(0.0, max);
        cx.notify();
    }

    /// Load what the current mode needs in the background.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let Some(spec) = self.spec.clone() else {
            self.show(Body::Message("".into()));
            cx.notify();
            return;
        };
        let mode = self.mode;
        let cached_diff = self.diff.clone();
        self.show(Body::Loading);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { load_body(&spec, mode, cached_diff) }).await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                let (body, diff) = result;
                if diff.is_some() {
                    this.diff = diff;
                }
                this.lfs = this.diff.as_deref().is_some_and(gitnamoo_core::history::diff_is_lfs_pointer);
                this.show(body);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selection.drag_to(ev.position) {
            cx.notify();
        }
    }
}

/// Runs off the UI thread. Returns the body and, if computed, the diff (cached
/// so switching between 변경/비교 doesn't run git again).
/// Image files are shown as pictures: 수정 전/후 side by side, or the one asked for.
fn load_images(spec: &CodeSpec, mode: CodeMode, format: gpui::ImageFormat) -> Body {
    use image_view::{missing, side};
    let before = || match (spec.file.kind, spec.parent) {
        (ChangeKind::Added, _) => missing("수정 전", "이 커밋에서 새로 추가된 이미지입니다"),
        (_, None) => missing("수정 전", "첫 커밋입니다"),
        (_, Some(p)) => {
            let path = spec.file.old_path.as_deref().unwrap_or(&spec.file.path);
            side("수정 전", format, cli::file_at(&spec.workdir, p, path).map_err(|e| format!("{e:#}")))
        }
    };
    let after = || match spec.file.kind {
        ChangeKind::Deleted => missing("수정 후", "이 커밋에서 삭제된 이미지입니다"),
        _ => side("수정 후", format, cli::file_at(&spec.workdir, spec.commit, &spec.file.path).map_err(|e| format!("{e:#}"))),
    };
    let sides = match mode {
        CodeMode::Before => vec![before()],
        CodeMode::After => vec![after()],
        CodeMode::Current => {
            let p = spec.workdir.join(&spec.file.path);
            vec![if p.exists() {
                side("현재 파일", format, std::fs::read(&p).map_err(|e| e.to_string()))
            } else {
                missing("현재 파일", "지금 작업 폴더에는 이 파일이 없습니다")
            }]
        }
        CodeMode::Diff | CodeMode::Split => vec![before(), after()],
    };
    Body::Images(sides)
}

fn load_body(spec: &CodeSpec, mode: CodeMode, cached: Option<Arc<FileDiff>>) -> (Body, Option<Arc<FileDiff>>) {
    if let Some(staged) = spec.work {
        return load_work_body(spec, staged, mode, cached);
    }
    if let Some(format) = image_view::format_for(&spec.file.path) {
        return (load_images(spec, mode, format), None);
    }
    let diff = || -> Result<Arc<FileDiff>, String> {
        match &cached {
            Some(d) => Ok(d.clone()),
            None => cli::commit_file_diff(&spec.workdir, spec.commit, spec.parent, &spec.file)
                .map(Arc::new)
                .map_err(|e| format!("{e:#}")),
        }
    };
    match mode {
        CodeMode::Diff => match diff() {
            Ok(d) if d.binary => (Body::Message("바이너리 파일입니다".into()), Some(d)),
            Ok(d) => (Body::Lines(d.clone(), None), Some(d)),
            Err(e) => (Body::Message(e.into()), None),
        },
        CodeMode::Split => match diff() {
            Ok(d) if d.binary => (Body::Message("바이너리 파일입니다".into()), Some(d)),
            Ok(d) => (Body::Split(Arc::new(cli::split_rows(&d))), Some(d)),
            Err(e) => (Body::Message(e.into()), None),
        },
        CodeMode::Before => {
            if spec.file.kind == ChangeKind::Added {
                return (Body::Message("이 커밋에서 새로 추가된 파일이라 수정 전 내용이 없습니다".into()), None);
            }
            let Some(parent) = spec.parent else {
                return (Body::Message("첫 커밋이라 수정 전 내용이 없습니다".into()), None);
            };
            let d = diff().ok();
            let removed: HashSet<u32> =
                d.iter().flat_map(|d| d.lines.iter()).filter(|l| l.kind == LineKind::Removed).filter_map(|l| l.old_no).collect();
            let path = spec.file.old_path.as_deref().unwrap_or(&spec.file.path);
            let bytes = cli::file_at(&spec.workdir, parent, path).map_err(|e| format!("{e:#}"));
            (file_body(bytes, |n| if removed.contains(&n) { Mark::Removed } else { Mark::None }), d)
        }
        CodeMode::After => {
            if spec.file.kind == ChangeKind::Deleted {
                return (Body::Message("이 커밋에서 삭제된 파일이라 수정 후 내용이 없습니다".into()), None);
            }
            let d = diff().ok();
            let added = added_lines(d.as_deref());
            let bytes = cli::file_at(&spec.workdir, spec.commit, &spec.file.path).map_err(|e| format!("{e:#}"));
            (file_body(bytes, |n| if added.contains(&n) { Mark::Added } else { Mark::None }), d)
        }
        CodeMode::Current => {
            let p = spec.workdir.join(&spec.file.path);
            if !p.exists() {
                return (Body::Message("지금 작업 폴더에는 이 파일이 없습니다".into()), None);
            }
            let d = diff().ok();
            let added = added_lines(d.as_deref());
            let bytes = std::fs::read(&p).map_err(|e| e.to_string());
            // Map each current line back to its line in the commit's version:
            // unchanged lines keep the commit's colour, lines edited since are `Later`.
            let since = cli::worktree_vs_commit(&spec.workdir, spec.commit, &spec.file.path).ok();
            let marks: Option<std::collections::HashMap<u32, Mark>> = since.filter(|s| !s.lines.is_empty()).map(|s| {
                s.lines
                    .iter()
                    .filter_map(|l| match l.kind {
                        LineKind::Added => Some((l.new_no?, Mark::Later)),
                        LineKind::Context => {
                            let m = if l.old_no.is_some_and(|o| added.contains(&o)) { Mark::Added } else { Mark::None };
                            Some((l.new_no?, m))
                        }
                        _ => None,
                    })
                    .collect()
            });
            let body = match marks {
                // Same as the commit's version: colour like 수정 후.
                None => file_body(bytes, |n| if added.contains(&n) { Mark::Added } else { Mark::None }),
                Some(m) => file_body(bytes, |n| m.get(&n).copied().unwrap_or(Mark::None)),
            };
            (body, d)
        }
    }
}

/// A 작업사항 change: 수정 전 is HEAD (staged) or the index (not staged), 수정 후
/// the index (staged) or the working folder (not staged). 현재 파일 is not offered.
fn load_work_body(spec: &CodeSpec, staged: bool, mode: CodeMode, cached: Option<Arc<FileDiff>>) -> (Body, Option<Arc<FileDiff>>) {
    let (wd, path) = (&spec.workdir, spec.file.path.as_str());
    let untracked = spec.file.kind == ChangeKind::Untracked;
    let err = |e: anyhow::Error| format!("{e:#}");
    let before = || -> Option<Result<Vec<u8>, String>> {
        match (staged, spec.file.kind) {
            (_, ChangeKind::Untracked) | (true, ChangeKind::Added) => None,
            (true, _) => Some(cli::file_at_head(wd, spec.file.old_path.as_deref().unwrap_or(path)).map_err(err)),
            (false, _) => Some(cli::file_in_index(wd, path).map_err(err)),
        }
    };
    let after = || -> Option<Result<Vec<u8>, String>> {
        match (staged, spec.file.kind) {
            (_, ChangeKind::Deleted) => None,
            (true, _) => Some(cli::file_in_index(wd, path).map_err(err)),
            (false, _) => Some(std::fs::read(wd.join(path)).map_err(|e| e.to_string())),
        }
    };
    if let Some(format) = image_view::format_for(path) {
        use image_view::{missing, side};
        let old = || before().map_or_else(|| missing("수정 전", "새 파일입니다"), |b| side("수정 전", format, b));
        let new = || after().map_or_else(|| missing("수정 후", "삭제된 파일입니다"), |b| side("수정 후", format, b));
        let sides = match mode {
            CodeMode::Before => vec![old()],
            CodeMode::After | CodeMode::Current => vec![new()],
            CodeMode::Diff | CodeMode::Split => vec![old(), new()],
        };
        return (Body::Images(sides), None);
    }
    let diff = || -> Result<Arc<FileDiff>, String> {
        match &cached {
            Some(d) => Ok(d.clone()),
            None => cli::working_diff(wd, path, staged, untracked).map(Arc::new).map_err(err),
        }
    };
    match mode {
        CodeMode::Diff | CodeMode::Split => match diff() {
            Ok(d) if d.binary => (Body::Message("바이너리 파일입니다".into()), Some(d)),
            Ok(d) if mode == CodeMode::Diff => (Body::Lines(d.clone(), None), Some(d)),
            Ok(d) => (Body::Split(Arc::new(cli::split_rows(&d))), Some(d)),
            Err(e) => (Body::Message(e.into()), None),
        },
        CodeMode::Before => {
            let Some(bytes) = before() else { return (Body::Message("새 파일이라 수정 전 내용이 없습니다".into()), None) };
            let d = diff().ok();
            let removed: HashSet<u32> =
                d.iter().flat_map(|d| d.lines.iter()).filter(|l| l.kind == LineKind::Removed).filter_map(|l| l.old_no).collect();
            (file_body(bytes, |n| if removed.contains(&n) { Mark::Removed } else { Mark::None }), d)
        }
        CodeMode::After | CodeMode::Current => {
            let Some(bytes) = after() else { return (Body::Message("삭제한 파일이라 수정 후 내용이 없습니다".into()), None) };
            let d = diff().ok();
            let added = added_lines(d.as_deref());
            (file_body(bytes, |n| if added.contains(&n) { Mark::Added } else { Mark::None }), d)
        }
    }
}

fn added_lines(d: Option<&FileDiff>) -> HashSet<u32> {
    d.iter().flat_map(|d| d.lines.iter()).filter(|l| l.kind == LineKind::Added).filter_map(|l| l.new_no).collect()
}

/// Whole-file text as numbered lines (reusing the diff line type).
fn file_body(bytes: Result<Vec<u8>, String>, mark: impl Fn(u32) -> Mark) -> Body {
    let bytes = match bytes {
        Ok(b) => b,
        Err(e) => return Body::Message(e.into()),
    };
    if bytes.len() > MAX_FILE_BYTES {
        return Body::Message(format!("파일이 너무 커서 표시하지 않습니다 ({} MB)", bytes.len() / (1024 * 1024)).into());
    }
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Body::Message("바이너리 파일입니다".into());
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<DiffLine> = text
        .lines()
        .enumerate()
        .map(|(i, l)| DiffLine { kind: LineKind::Context, old_no: None, new_no: Some(i as u32 + 1), text: l.replace('\t', "    ").into() })
        .collect();
    let marks: Arc<[Mark]> = (1..=lines.len() as u32).map(mark).collect();
    Body::Lines(Arc::new(FileDiff { lines, truncated: false, binary: false }), Some(marks))
}

/// What the colours mean in the current mode.
/// One code row: line number column(s), +/- sign for diffs, then the text,
/// which is never clipped so the list can scroll sideways.
fn code_row(ix: usize, line: &DiffLine, text: AnyElement, mark: Option<Mark>) -> AnyElement {
    let whole_file = mark.is_some();
    let bg = match mark {
        Some(Mark::Removed) => Some(theme::diff_removed_bg()),
        Some(Mark::Added) => Some(theme::diff_added_bg()),
        Some(Mark::Later) => Some(theme::diff_later_bg()),
        Some(Mark::None) => None,
        None => match line.kind {
            LineKind::Added => Some(theme::diff_added_bg()),
            LineKind::Removed => Some(theme::diff_removed_bg()),
            LineKind::Hunk => Some(theme::diff_hunk_bg()),
            _ => None,
        },
    };
    let num = |n: Option<u32>| {
        div()
            .w(px(NUM_W))
            .flex_shrink_0()
            .pr_2()
            .flex()
            .justify_end()
            .text_color(theme::text_muted())
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    let sign = match line.kind {
        LineKind::Added => "+",
        LineKind::Removed => "-",
        _ => " ",
    };
    div()
        .id(ix)
        .flex()
        .min_w_full()
        .h(px(DIFF_ROW_H))
        .items_center()
        .pr_4()
        .font_family(theme::MONO)
        .text_xs()
        .whitespace_nowrap()
        .when_some(bg, |d, bg| d.bg(bg))
        .when(line.kind == LineKind::Hunk, |d| d.text_color(theme::text_muted()))
        .when(!whole_file, |d| d.child(num(line.old_no)))
        .child(num(line.new_no))
        .when(!whole_file, |d| d.child(div().w(px(14.)).flex_shrink_0().child(sign)))
        .child(div().flex_shrink_0().child(text))
        .into_any_element()
}

/// One column of a comparison row: number + text shifted by the shared offset,
/// clipped to exactly half the row so it never spills into the other side.
fn split_side(number: Option<u32>, text: AnyElement, changed: bool, empty: bool, added: bool, offset: f32) -> AnyElement {
    let bg = if empty {
        Some(theme::code_gutter_bg())
    } else if changed && added {
        Some(theme::diff_added_bg())
    } else if changed {
        Some(theme::diff_removed_bg())
    } else {
        None
    };
    div()
        .flex()
        .w(relative(0.5))
        .flex_shrink_0()
        .h_full()
        .items_center()
        .overflow_hidden()
        .when_some(bg, |d, bg| d.bg(bg))
        .child(
            div()
                .w(px(NUM_W))
                .flex_shrink_0()
                .pr_2()
                .flex()
                .justify_end()
                .text_color(theme::text_muted())
                .child(number.map(|n| n.to_string()).unwrap_or_default()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(div().flex_shrink_0().ml(px(-offset)).whitespace_nowrap().child(text)),
        )
        .into_any_element()
}

/// 변경 / 비교 / 수정 전 / 수정 후 / 현재 파일 (no 현재 파일 for a 작업사항 change).
pub fn mode_tabs(current: CodeMode, work: bool, on_pick: impl Fn(CodeMode, &mut App) + 'static) -> impl IntoElement {
    let on_pick = std::rc::Rc::new(on_pick);
    let current = if work && current == CodeMode::Current { CodeMode::After } else { current };
    let mut modes = div().flex().flex_shrink_0().items_center().gap_px().p_px().rounded_md().bg(theme::toolbar_bg());
    for m in CodeMode::ALL.into_iter().filter(|m| !(work && *m == CodeMode::Current)) {
        let active = m == current;
        let on_pick = on_pick.clone();
        modes = modes.child(
            div()
                .id(m.key())
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .border_1()
                .when(active, |d| d.bg(theme::bg()).border_color(theme::border()))
                .when(!active, |d| d.border_color(gpui::transparent_black()).hover(|s| s.bg(theme::hover())))
                .tooltip(move |_, cx| crate::view::tooltip(m.tip(), cx))
                .child(gpui::svg().path(m.icon()).size(px(14.)).text_color(if active { theme::text() } else { theme::text_muted() }))
                .on_click(move |_, _, cx| on_pick(m, cx)),
        );
    }
    modes
}

/// An icon button in a code header (the tooltip names it; the pane can be narrow).
fn header_button(
    id: &'static str,
    icon: &'static str,
    tip: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(move |_, cx| crate::view::tooltip(tip, cx))
        .child(gpui::svg().path(icon).size(px(14.)).text_color(theme::text_soft()))
        .on_click(on_click)
}

pub fn history_button(on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    header_button("file-history", crate::icons::HISTORY, "파일 이력: 이 파일을 바꾼 커밋 목록을 여기에 보여 줍니다", on_click)
}

pub fn blame_button(on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    header_button("file-blame", crate::icons::BLAME, "줄마다 작성자: 줄마다 마지막으로 바꾼 커밋과 작성자를 여기에 보여 줍니다 (blame)", on_click)
}

/// "새 탭에서 보기" at the right end of a code header.
pub fn open_tab_button(on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    header_button("open-in-tab", crate::icons::OPEN_TAB, "새 탭에서 보기", on_click)
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selection.begin_frame();
        // A code tab's 파일 이력 / 줄마다 작성자 replaces the header and the code.
        let tool: Option<AnyElement> = self.tool.as_ref().map(|t| t.render());
        let work = self.spec.as_ref().is_some_and(|s| s.work.is_some());
        let view = cx.entity().downgrade();
        let modes = mode_tabs(self.mode, work, move |m, cx| {
            view.update(cx, |this, cx| this.set_mode(m, cx)).ok();
        });
        let toolbar = self.toolbar.then(|| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .h(px(if self.standalone { 40. } else { 32. }))
                .pl_3()
                .pr_1p5()
                .flex_shrink_0()
                .border_b_1()
                .border_color(theme::border())
                .bg(theme::sidebar_bg())
                .child(modes)
                .child(
                    // The path is selectable text: drag (or double-click) and ⌘C to copy.
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .when_some(self.spec.as_ref().map(|s| s.header_text(self.standalone)), |d, text| {
                            d.child(self.selection.text(Doc::Info(0), 0, text, cx))
                        }),
                )
                .when(self.lfs, |d| d.child(lfs_badge()))
                .when_some(self.spec.as_ref().filter(|_| self.file_tools), |d, spec| {
                    let path = spec.file.path.clone();
                    let blame = spec.can_blame().then(|| (spec.file.path.clone(), spec.work.is_none().then_some(spec.commit)));
                    d.child(history_button(cx.listener(move |this, _, _, cx| this.file_tool(ShowFileTool::History(path.clone()), cx))))
                        .when_some(blame, |d, (path, rev)| {
                            d.child(blame_button(cx.listener(move |this, _, _, cx| this.file_tool(ShowFileTool::Blame(path.clone(), rev), cx))))
                        })
                })
                .when(!self.standalone && self.spec.is_some(), |d| {
                    d.child(open_tab_button(cx.listener(|this, _, _, cx| {
                        if let Some(spec) = this.spec.clone() {
                            cx.emit(OpenInTab(spec, this.mode));
                        }
                    })))
                })
        });

        let body: AnyElement = match &self.body {
            Body::Loading => div().p_3().text_sm().text_color(theme::text_muted()).child("불러오는 중…").into_any_element(),
            Body::Images(sides) => image_view::preview(sides),
            Body::Message(m) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme::text_muted())
                .child(m.clone())
                .into_any_element(),
            Body::Lines(lines, marks) => {
                let lines = lines.clone();
                let marks = marks.clone();
                // The longest line sets the scrollable width.
                let longest = lines.lines.iter().enumerate().max_by_key(|(_, l)| l.text.len()).map(|(i, _)| i);
                let list = uniform_list(
                    "code-lines",
                    lines.lines.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                        range
                            .map(|ix| {
                                let line = &lines.lines[ix];
                                let text = this.selection.text(Doc::Diff, ix as u32, line.text.to_string(), cx);
                                code_row(ix, line, text, marks.as_ref().map(|m| m[ix]))
                            })
                            .collect()
                    }),
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(longest)
                .track_scroll(&self.scroll)
                .flex_1();
                let handle = scrollbar::base(&self.scroll);
                scrollbar::with_vertical("code-sb", list, handle.clone())
                    .child(scrollbar::Scrollbar::horizontal("code-hsb", handle))
                    .into_any_element()
            }
            Body::Split(rows) => {
                let rows = rows.clone();
                let header = div()
                    .flex()
                    .h(px(24.))
                    .flex_shrink_0()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().flex_1().px_3().flex().items_center().child("수정 전"))
                    .child(div().w(px(1.)).h_full().bg(theme::border()))
                    .child(div().flex_1().px_3().flex().items_center().child("수정 후"));
                let offset = self.split_x;
                let list = uniform_list(
                    "code-split",
                    rows.len(),
                    cx.processor(move |this, range: std::ops::Range<usize>, _w, cx| {
                        range
                            .map(|ix| {
                                let base = div().id(ix).w_full().h(px(DIFF_ROW_H)).flex().font_family(theme::MONO).text_xs();
                                let r = ix as u32;
                                match &rows[ix] {
                                    SplitRow::Hunk(t) => base
                                        .items_center()
                                        .pl(px(NUM_W))
                                        .overflow_hidden()
                                        .bg(theme::diff_hunk_bg())
                                        .text_color(theme::text_muted())
                                        .child(this.selection.text(Doc::SplitLeft, r, t.to_string(), cx)),
                                    SplitRow::Lines { left, right } => {
                                        let side = |s: &Option<(u32, Box<str>, bool)>, doc: Doc, added: bool, this: &mut CodeView, cx: &mut Context<CodeView>| {
                                            let text = this.selection.text(doc, r, s.as_ref().map(|s| s.1.to_string()).unwrap_or_default(), cx);
                                            split_side(s.as_ref().map(|s| s.0), text, s.as_ref().is_some_and(|s| s.2), s.is_none(), added, offset)
                                        };
                                        let l = side(left, Doc::SplitLeft, false, this, cx);
                                        let rr = side(right, Doc::SplitRight, true, this, cx);
                                        base.child(l).child(div().w(px(1.)).h_full().flex_shrink_0().bg(theme::border())).child(rr)
                                    }
                                }
                            })
                            .collect()
                    }),
                )
                // Rows are exactly the list's width, so the list itself never scrolls
                // sideways; this just stops horizontal swipes turning into vertical
                // scrolling, and lets them reach `on_split_scroll`.
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .track_scroll(&self.scroll)
                .flex_1();
                div()
                    .id("split-wrap")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .on_scroll(cx.listener(Self::on_split_scroll))
                    .child(header)
                    .child(scrollbar::with_vertical("split-sb", list, scrollbar::base(&self.scroll)))
                    .into_any_element()
            }
        };

        div()
            .key_context("CodeView")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::close_file_tool))
            // Focus on any click (capture phase) so ⌘A/⌘C reach this view.
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selection.clear() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.selection.end_drag()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.selection.end_drag()))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg())
            .text_color(theme::text())
            .when_some(tool, |d, tool| d.child(tool))
            .when(self.tool.is_none(), |d| d.children(toolbar).child(body))
    }
}

/// "LFS 파일" label for a Git LFS pointer file (also used by 작업사항).
pub fn lfs_badge() -> impl IntoElement {
    div()
        .id("lfs-badge")
        .flex_shrink_0()
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::border())
        .text_xs()
        .text_color(theme::text_muted())
        .tooltip(|_, cx| crate::view::tooltip("Git LFS 포인터 파일입니다. 실제 내용은 LFS 저장소에 있습니다.", cx))
        .child("LFS 파일")
}

impl gpui::Focusable for CodeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::CodeMode;

    #[test]
    fn mode_keys_round_trip() {
        for m in CodeMode::ALL {
            assert_eq!(CodeMode::from_key(m.key()), m);
        }
        assert_eq!(CodeMode::from_key("before"), CodeMode::Before);
        assert_eq!(CodeMode::from_key("nonsense"), CodeMode::Diff);
    }
}
