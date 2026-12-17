//! The 작업사항 diff header, matching the commits screen's code view: 변경 / 비교 /
//! 수정 전 / 수정 후, the path, "파일 이력", "줄마다 작성자" and "새 탭에서 보기".
//! 변경 is this screen's own diff (with hunk and line staging); the other modes
//! and the file tools are shown in the same place.

use gitnamoo_core::cli::{ChangeKind, FileChange};
use gpui::AnyElement;

use super::*;
use crate::code_view::{self, CodeMode, CodeSpec, CodeView};
use crate::file_tools::{BlameView, FileHistoryView, FileTool, FileToolEvent};

impl ChangesView {
    pub(super) fn new_code_view(cx: &mut Context<Self>) -> Entity<CodeView> {
        // A mode picked here or in any code view: load it and redraw the header.
        cx.observe_global::<code_view::ModeSetting>(|this, cx| {
            this.push_code_spec(cx);
            cx.notify();
        })
        .detach();
        cx.new(|cx| CodeView::new(false, cx).without_toolbar())
    }

    /// The shown change as a code spec (also what "새 탭에서 보기" opens).
    fn work_spec(&self, staged: bool, path: &str) -> Option<CodeSpec> {
        let workdir = self.workdir.clone()?;
        let e = self.entry(staged, path)?;
        let kind = if staged { e.staged } else { e.unstaged }.unwrap_or(ChangeKind::Modified);
        let file = FileChange { kind, path: e.path.clone(), old_path: e.old_path.clone() };
        Some(CodeSpec::work(workdir, file, staged))
    }

    /// A file was picked or reloaded: keep the other modes and the tools in step.
    pub(super) fn sync_code(&mut self, staged: bool, path: &str, cx: &mut Context<Self>) {
        if self.file_tool.as_ref().is_some_and(|t| t.path(cx) != path) {
            self.file_tool = None;
        }
        self.code_spec = self.work_spec(staged, path);
        self.push_code_spec(cx);
    }

    /// Nothing picked: no code, no tools.
    pub(super) fn clear_code(&mut self, cx: &mut Context<Self>) {
        self.file_tool = None;
        self.code_spec = None;
        self.code.update(cx, |v, cx| v.set_spec(None, cx));
    }

    /// The code view loads only when a mode other than 변경 is showing.
    fn push_code_spec(&mut self, cx: &mut Context<Self>) {
        if code_view::global_mode(cx) == CodeMode::Diff {
            return;
        }
        let spec = self.code_spec.clone();
        self.code.update(cx, |v, cx| v.set_spec(spec, cx));
    }

    /// 변경 shows this screen's own diff; the other modes show the code view.
    pub(super) fn showing_code(&self, cx: &App) -> bool {
        code_view::global_mode(cx) != CodeMode::Diff && self.code_spec.is_some() && self.conflict_doc.is_none()
    }

    fn on_file_tool(&mut self, ev: &FileToolEvent, cx: &mut Context<Self>) {
        match ev {
            FileToolEvent::Close => {
                self.close_file_tool(cx);
            }
            FileToolEvent::GoTo(id) => cx.emit(ChangesEvent::GoToCommit(*id)),
            FileToolEvent::OpenCommit(id) => cx.emit(ChangesEvent::OpenCommit(*id)),
        }
    }

    /// Esc: close 파일 이력 / 줄마다 작성자. Returns whether one was open.
    pub fn close_file_tool(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.file_tool.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    fn open_history(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        let view = cx.new(|cx| FileHistoryView::new(workdir, path, cx));
        let sub = cx.subscribe(&view, |this, _, ev: &FileToolEvent, cx| this.on_file_tool(ev, cx));
        self.file_tool = Some(FileTool::History { view, _sub: sub });
        cx.notify();
    }

    fn open_blame(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        let view = cx.new(|cx| BlameView::new(workdir, path, None, cx));
        let sub = cx.subscribe(&view, |this, _, ev: &FileToolEvent, cx| this.on_file_tool(ev, cx));
        self.file_tool = Some(FileTool::Blame { view, _sub: sub });
        cx.notify();
    }

    /// The open file tool in place of the diff.
    pub(super) fn render_file_tool(&self) -> Option<AnyElement> {
        self.file_tool.as_ref().map(|t| t.render())
    }

    /// Mode tabs for the header (not for a conflict, which has its own view).
    pub(super) fn header_modes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.conflict_doc.is_some() || self.code_spec.is_none() {
            return None;
        }
        Some(code_view::mode_tabs(code_view::global_mode(cx), true, code_view::set_global_mode).into_any_element())
    }

    /// 파일 이력 · 줄마다 작성자 · 새 탭에서 보기, at the header's right end.
    pub(super) fn header_tools(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(spec) = self.code_spec.clone() else { return Vec::new() };
        let path = spec.file.path.clone();
        let mut out = vec![
            code_view::history_button(cx.listener(move |this, _, _, cx| this.open_history(path.clone(), cx))).into_any_element(),
        ];
        if spec.can_blame() {
            let path = spec.file.path.clone();
            out.push(code_view::blame_button(cx.listener(move |this, _, _, cx| this.open_blame(path.clone(), cx))).into_any_element());
        }
        out.push(
            code_view::open_tab_button(cx.listener(move |_, _, _, cx| {
                cx.emit(ChangesEvent::OpenInTab(spec.clone(), code_view::global_mode(cx)));
            }))
            .into_any_element(),
        );
        out
    }
}
