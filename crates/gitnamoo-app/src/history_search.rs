//! Commits screen: shared state of the history features, and commit search
//! (⌘F / Ctrl+F) — filter the list by message, author, hash, or `path:<file>`.

use std::collections::HashMap;
use std::time::Duration;

use gitnamoo_core::history::{self, CommitIndex, Query, Signature, Submodule};
use gpui::{KeyBinding, actions};

use super::history_extras::{TagPrompt, UndoToast};
use super::history_panels::Panel;
use super::history_rebase::RebasePanel;
use super::*;

actions!(gitnamoo, [FindCommits, CloseHistoryPanel, ShowReflog]);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new(sec!("f"), FindCommits, Some("RepoView")), KeyBinding::new("escape", CloseHistoryPanel, Some("RepoView"))]
}

/// Wait this long after the last keystroke before searching.
const DEBOUNCE: Duration = Duration::from_millis(180);

/// Everything the commits-screen features keep in `RepoView`.
#[derive(Default)]
pub(crate) struct HistoryState {
    pub(super) search: Option<Search>,
    /// Built on the first text search, dropped on reload.
    pub(super) index: Option<Arc<SearchIndex>>,
    pub(super) panel: Option<Panel>,
    pub(super) rebase: Option<RebasePanel>,
    pub(super) tag_prompt: Option<TagPrompt>,
    pub(super) undo: Option<UndoToast>,
    pub(super) undo_seq: u64,
    /// Signature state of the commit in the inspector.
    pub(super) signature: Option<(ObjectId, Signature)>,
    pub(super) submodules: Arc<[Submodule]>,
}

pub(crate) struct Search {
    input: Entity<TextInput>,
    query: String,
    /// Matching history rows, top to bottom; `None` while the query is empty.
    results: Option<Arc<[usize]>>,
    pending: bool,
    error: Option<SharedString>,
    generation: u64,
    scroll: UniformListScrollHandle,
    _sub: Subscription,
}

pub(crate) struct SearchIndex {
    commits: CommitIndex,
    rows: HashMap<ObjectId, u32>,
}

fn row_map(h: &History) -> HashMap<ObjectId, u32> {
    h.ids.iter().enumerate().map(|(i, id)| (*id, i as u32)).collect()
}

impl RepoView {
    pub(super) fn find_commits(&mut self, _: &FindCommits, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.is_none() {
            return;
        }
        if self.mode != Mode::Commits {
            self.show_commits(&ShowCommits, window, cx);
        }
        if let Some(s) = &self.hx.search {
            s.input.update(cx, |i, cx| i.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| TextInput::new("메시지·작성자·커밋 해시, 또는 path:파일경로", cx));
        let sub = cx.observe(&input, |this, input, cx| {
            let q = input.read(cx).text().trim().to_string();
            if let Some(s) = this.hx.search.as_mut()
                && s.query != q
            {
                s.query = q;
                this.run_search(cx);
            }
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.hx.search = Some(Search {
            input,
            query: String::new(),
            results: None,
            pending: false,
            error: None,
            generation: 0,
            scroll: UniformListScrollHandle::new(),
            _sub: sub,
        });
        cx.notify();
    }

    /// Esc: close the topmost commits-screen panel, or the search.
    pub(super) fn close_history_panel(&mut self, _: &CloseHistoryPanel, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_top_dialog(window, cx) || self.close_branch_search_if_focused(window, cx) {
            return;
        }
        // 작업사항: Esc closes its 파일 이력 / 줄마다 작성자.
        if self.mode == Mode::Changes && self.changes_view.update(cx, |c, cx| c.close_file_tool(cx)) {
            return;
        }
        // Then the commit search or 커밋 정리 over it, then the 작업사항 panel itself.
        if self.mode == Mode::Changes {
            if self.hx.rebase.take().is_none() && self.hx.search.take().is_none() {
                self.close_changes(cx);
            }
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let closed_panel = self.hx.tag_prompt.take().is_some() || self.hx.rebase.take().is_some() || self.hx.panel.take().is_some();
        if !closed_panel && self.hx.search.take().is_some() {
            if let Some(ix) = self.selected {
                self.commit_scroll.scroll_to_item(ix, ScrollStrategy::Center);
            }
        } else if !closed_panel {
            cx.propagate();
            return;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_history_panel(&CloseHistoryPanel, window, cx);
    }

    /// After every (re)load: the old index no longer matches the rows.
    pub(super) fn history_reloaded(&mut self, cx: &mut Context<Self>) {
        self.hx.index = None;
        if self.hx.search.as_ref().is_some_and(|s| !s.query.is_empty()) {
            self.run_search(cx);
        }
        self.load_submodules(cx);
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let (Some(repo), Some(history)) = (&self.repo, self.history.clone()) else { return };
        let workdir = repo.workdir().to_path_buf();
        let index = self.hx.index.clone();
        let Some(s) = self.hx.search.as_mut() else { return };
        s.generation += 1;
        let generation = s.generation;
        s.error = None;
        let query = history::parse_query(&s.query);
        if query == Query::Empty {
            s.results = None;
            s.pending = false;
            cx.notify();
            return;
        }
        s.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let current = this.update(cx, |this, _| this.hx.search.as_ref().is_some_and(|s| s.generation == generation));
            if !matches!(current, Ok(true)) {
                return;
            }
            let res = cx
                .background_executor()
                .spawn(async move {
                    match query {
                        Query::Path(p) => {
                            let ids = history::commits_touching(&workdir, &p)?;
                            let rows = row_map(&history);
                            let mut out: Vec<usize> = ids.iter().filter_map(|id| rows.get(id)).map(|r| *r as usize).collect();
                            out.sort_unstable();
                            anyhow::Ok((out, None))
                        }
                        Query::Text(terms) => {
                            let (index, fresh) = match index {
                                Some(i) => (i, false),
                                None => (Arc::new(SearchIndex { commits: CommitIndex::load(&workdir)?, rows: row_map(&history) }), true),
                            };
                            let mut out: Vec<usize> =
                                index.commits.search(&terms).iter().filter_map(|id| index.rows.get(id)).map(|r| *r as usize).collect();
                            out.sort_unstable();
                            Ok((out, fresh.then_some(index)))
                        }
                        Query::Empty => Ok((Vec::new(), None)),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(s) = this.hx.search.as_mut().filter(|s| s.generation == generation) else { return };
                s.pending = false;
                match res {
                    Ok((rows, index)) => {
                        s.results = Some(rows.into());
                        s.scroll.scroll_to_item(0, ScrollStrategy::Top);
                        if index.is_some() {
                            this.hx.index = index;
                        }
                    }
                    Err(e) => s.error = Some(format!("{e:#}").into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Rows shown while a search is active.
    pub(super) fn search_rows(&self) -> Option<Arc<[usize]>> {
        self.hx.search.as_ref()?.results.clone()
    }

    /// ↑/↓ while filtered: move within the results. Returns whether it handled the key.
    pub(super) fn step_filtered(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(rows) = self.search_rows() else { return false };
        if rows.is_empty() {
            return true;
        }
        let pos = self.selected.and_then(|s| rows.iter().position(|r| *r == s));
        let next = match (pos, down) {
            (None, _) => 0,
            (Some(p), true) => (p + 1).min(rows.len() - 1),
            (Some(p), false) => p.saturating_sub(1),
        };
        self.select(rows[next], cx);
        if let Some(s) = &self.hx.search {
            s.scroll.scroll_to_item(next, ScrollStrategy::Top);
        }
        true
    }

    pub(super) fn render_search_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.hx.search.as_ref()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(40.))
                .px_3()
                .flex_shrink_0()
                .bg(theme::sidebar_bg())
                .border_b_1()
                .border_color(theme::border())
                .child(icon(icons::SEARCH, theme::text_muted()))
                .child(div().flex_1().min_w_0().child(s.input.clone()))
                .child(crate::modal::close_icon("search-close", cx.listener(|this, _, window, cx| this.close_search(window, cx))))
                .into_any_element(),
        )
    }

    /// The commit list while filtered: only matching rows, graph lines hidden.
    pub(super) fn render_filtered_commits(&self, rows: Arc<[usize]>, cx: &mut Context<Self>) -> AnyElement {
        let Some(history) = self.history.clone() else { return div().flex_1().into_any_element() };
        let Some(scroll) = self.hx.search.as_ref().map(|s| s.scroll.clone()) else { return div().into_any_element() };
        let cols = self.cols;
        let graph_w = f32::from(graph_paint::width_for(1));
        let count = rows.len();
        let list = uniform_list(
            "commits-filtered",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let (multi, primary) = (this.multi.clone(), this.selected);
                let is_sel = move |ix: usize| if multi.len() > 1 { multi.contains(&ix) } else { primary == Some(ix) };
                let head_branch = this.head_branch.clone();
                let now = date::now();
                let Some(repo) = this.repo.as_mut() else { return Vec::new() };
                range
                    .map(|i| {
                        let ix = rows[i];
                        let id = history.ids[ix];
                        let is_head = history.head_row == Some(ix as u32);
                        let cell = graph_paint::Cell {
                            row: Default::default(),
                            prev_lower: None,
                            next_upper: None,
                            prev_node: None,
                            trunk: None,
                            is_head,
                            ring: if is_sel(ix) { theme::selection().into() } else { theme::bg().into() },
                        };
                        let chips = history.labels.get(&(ix as u32)).map(|l| chips(l, head_branch.as_deref())).unwrap_or_default();
                        let dim = history.head_row.is_some() && !history.is_on_head(ix) && !history.is_stash(ix);
                        commit_row(ix, id, repo.summary(id), chips, dim, cell, cols, graph_w, is_head, is_sel(ix), now, cx)
                    })
                    .collect()
            }),
        )
        .track_scroll(&scroll)
        .flex_1()
        .h_full();
        let body: AnyElement = if count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme::text_muted())
                .child("맞는 커밋이 없습니다")
                .into_any_element()
        } else {
            scrollbar::with_vertical("commit-filtered-sb", list, scrollbar::base(&scroll)).into_any_element()
        };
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
            .child(body)
            .when(count > 0, |d| {
                d.child(column_splitter(Col::Author, ColEdge::Right(right_of_author), gap, cx))
                    .child(column_splitter(Col::Date, ColEdge::Right(right_of_date), gap, cx))
                    .child(column_splitter(Col::Sha, ColEdge::Right(right_of_sha), gap, cx))
            })
            .into_any_element()
    }
}
