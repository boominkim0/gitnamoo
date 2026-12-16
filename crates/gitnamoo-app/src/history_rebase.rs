//! "커밋 정리" (interactive rebase): pick an action per commit and reorder,
//! then run it without any editor window.

use gitnamoo_core::rebase_plan::{self, PlanCommit, PlanItem, Step};
use gitnamoo_core::undo;

use super::history_extras::UndoPlan;
use super::history_panels::{message_body, overlay_card};
use super::*;

/// Larger ranges are refused: one row per commit, each with its own input.
const MAX_COMMITS: usize = 300;

pub(crate) struct RebasePanel {
    base: Option<ObjectId>,
    /// Newest first, as in the commit list.
    rows: Vec<RebaseRow>,
    /// Why the plan cannot be shown (merge commits, not on this branch…).
    error: Option<String>,
    loading: bool,
    scroll: gpui::ScrollHandle,
}

struct RebaseRow {
    commit: PlanCommit,
    step: Step,
    subject: Entity<TextInput>,
}

impl RepoView {
    /// "여기부터 커밋 정리…": the commits from `row` up to HEAD.
    pub(super) fn open_rebase(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(repo), Some(h)) = (&self.repo, &self.history) else { return };
        let Some(&from) = h.ids.get(row) else { return };
        let workdir = repo.workdir().to_path_buf();
        self.hx.rebase = Some(RebasePanel { base: None, rows: Vec::new(), error: None, loading: true, scroll: gpui::ScrollHandle::new() });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { rebase_plan::plan_commits(&workdir, from) }).await;
            this.update_in(cx, |this, window, cx| {
                let Some(p) = this.hx.rebase.as_mut() else { return };
                p.loading = false;
                match res {
                    Err(e) => p.error = Some(format!("{e:#}")),
                    Ok((_, commits)) if commits.len() > MAX_COMMITS => {
                        p.error = Some(format!("정리할 커밋이 {}개로 너무 많습니다. {MAX_COMMITS}개 이하가 되도록 더 최근 커밋에서 시작하세요.", commits.len()))
                    }
                    Ok((base, commits)) => {
                        p.base = base;
                        let mut rows = Vec::with_capacity(commits.len());
                        for c in commits.into_iter().rev() {
                            let subject = cx.new(|cx| TextInput::new("커밋 메시지 첫 줄", cx));
                            let text = c.subject().to_string();
                            subject.update(cx, |i, cx| {
                                use gpui::EntityInputHandler;
                                i.replace_text_in_range(None, &text, window, cx)
                            });
                            rows.push(RebaseRow { commit: c, step: Step::Pick, subject });
                        }
                        p.rows = rows;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_rebase_step(&mut self, i: usize, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.hx.rebase.as_mut().and_then(|p| p.rows.get_mut(i)) else { return };
        row.step = step;
        if step == Step::Reword {
            row.subject.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn move_rebase_row(&mut self, i: usize, up: bool, cx: &mut Context<Self>) {
        let Some(p) = self.hx.rebase.as_mut() else { return };
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        if let Some(j) = j.filter(|j| *j < p.rows.len()) {
            p.rows.swap(i, j);
            cx.notify();
        }
    }

    /// The plan in todo order (oldest first). `subject` is passed for rows
    /// that show the message input.
    fn rebase_items(&self, cx: &App) -> Vec<PlanItem> {
        let Some(p) = &self.hx.rebase else { return Vec::new() };
        let shows = shows_subject(&p.rows);
        p.rows
            .iter()
            .zip(shows)
            .rev()
            .map(|(r, show)| PlanItem {
                commit: r.commit.clone(),
                step: r.step,
                subject: show.then(|| r.subject.read(cx).text().to_string()),
            })
            .collect()
    }

    fn run_rebase_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.hx.rebase.as_ref().map(|p| p.base) else { return };
        let items = self.rebase_items(cx);
        if rebase_plan::build_todo(&items, |_| String::new()).is_err() {
            return;
        }
        self.hx.rebase = None;
        window.focus(&self.focus, cx);
        self.run_git_undoable("커밋 정리", UndoPlan::Head(undo::Mode::Keep), move |wd| rebase_plan::run_plan(wd, base, &items), cx);
    }

    pub(super) fn render_rebase_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.hx.rebase.as_ref()?;
        let branch = self.head_branch.clone().unwrap_or_else(|| "HEAD".into());
        let view = cx.entity().downgrade();
        let close = std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.hx.rebase = None;
                window.focus(&this.focus, cx);
                cx.notify();
            })
            .ok();
        });
        let subtitle = format!("'{branch}' 브랜치의 커밋 {}개 · 위가 최신 커밋입니다", p.rows.len());
        let body = if p.loading {
            message_body("불러오는 중…")
        } else if let Some(e) = &p.error {
            message_body(e.clone())
        } else {
            self.render_rebase_rows(p, cx)
        };
        Some(overlay_card("rebase-panel", "커밋 정리".into(), subtitle, body, close))
    }

    fn render_rebase_rows(&self, p: &RebasePanel, cx: &mut Context<Self>) -> AnyElement {
        let shows = shows_subject(&p.rows);
        let n = p.rows.len();
        let mut list = div().id("rebase-rows").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().track_scroll(&p.scroll);
        for (i, r) in p.rows.iter().enumerate() {
            let mut steps = div().flex().flex_shrink_0().items_center().gap_px().p_px().rounded_md().bg(theme::toolbar_bg());
            for s in Step::ALL {
                let active = s == r.step;
                steps = steps.child(
                    div()
                        .id(SharedString::from(format!("rb-{i}-{s:?}")))
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .text_xs()
                        .cursor_pointer()
                        .when(active, |d| d.bg(theme::bg()).border_1().border_color(theme::border()).font_weight(FontWeight::MEDIUM))
                        .when(active && s == Step::Drop, |d| d.text_color(theme::danger()))
                        .when(!active, |d| d.text_color(theme::text_muted()).hover(|st| st.text_color(theme::text())))
                        .child(s.label())
                        .on_click(cx.listener(move |this, _, window, cx| this.set_rebase_step(i, s, window, cx))),
                );
            }
            let arrow = |id: String, label: &'static str, enabled: bool, up: bool, cx: &mut Context<Self>| {
                div()
                    .id(SharedString::from(id))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .when(!enabled, |d| d.opacity(0.3))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                            .on_click(cx.listener(move |this, _, _, cx| this.move_rebase_row(i, up, cx)))
                    })
                    .child(label)
            };
            let dropped = r.step == Step::Drop;
            let title: AnyElement = if shows[i] {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(r.subject.clone())
                    .when(r.step != Step::Reword, |d| {
                        d.child(div().text_xs().text_color(theme::text_muted()).child("위 커밋들을 합친 커밋의 제목입니다"))
                    })
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(dropped, |d| d.line_through().text_color(theme::text_dim()))
                    .when(matches!(r.step, Step::Squash | Step::Fixup), |d| d.text_color(theme::text_muted()))
                    .child(r.commit.subject().to_string())
                    .into_any_element()
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py(px(6.))
                    .border_b_1()
                    .border_color(theme::border())
                    .text_sm()
                    .child(arrow(format!("rb-up-{i}"), "▲", i > 0, true, cx))
                    .child(arrow(format!("rb-down-{i}"), "▼", i + 1 < n, false, cx))
                    .child(div().w(px(60.)).flex_shrink_0().font_family(theme::MONO).text_xs().text_color(theme::text_muted()).child(r.commit.id.to_hex_with_len(7).to_string()))
                    .child(title)
                    .child(steps),
            );
        }
        let error = rebase_plan::build_todo(&self.rebase_items(cx), |_| String::new()).err().map(|e| format!("{e:#}"));
        let can_run = error.is_none() && self.busy.is_none();
        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .flex_shrink_0()
            .border_t_1()
            .border_color(theme::border())
            .bg(theme::sidebar_bg())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .whitespace_normal()
                    .text_color(if error.is_some() { theme::warn_fg() } else { theme::text_muted() })
                    .child(error.unwrap_or_else(|| {
                        "합치기는 바로 아래(이전) 커밋에 합칩니다. 커밋 기록이 새로 쓰이니, 이미 올린 브랜치라면 강제로 올리기가 필요할 수 있습니다.".into()
                    })),
            )
            .child(small_button("rb-cancel".into(), "취소", false, cx.listener(|this, _, window, cx| {
                this.hx.rebase = None;
                window.focus(&this.focus, cx);
                cx.notify();
            })))
            .child(
                div()
                    .id("rb-run")
                    .px_3()
                    .py(px(3.))
                    .rounded_md()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::on_accent())
                    .bg(theme::accent())
                    .when(!can_run, |d| d.opacity(0.5))
                    .when(can_run, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)).on_click(cx.listener(|this, _, window, cx| this.run_rebase_plan(window, cx))))
                    .child("정리 시작"),
            );
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(div().relative().flex().flex_col().flex_1().min_h_0().child(list).child(scrollbar::Scrollbar::vertical("rb-sb", p.scroll.clone())))
            .child(footer)
            .into_any_element()
    }
}

/// Rows (newest first) that show a message input: rewording, or the commit
/// that newer squash/fixup rows are merged into.
fn shows_subject(rows: &[RebaseRow]) -> Vec<bool> {
    let mut out = vec![false; rows.len()];
    // Walk oldest → newest; a squash/fixup row marks the nearest older kept row.
    let mut base: Option<usize> = None;
    for i in (0..rows.len()).rev() {
        match rows[i].step {
            Step::Pick | Step::Reword => {
                base = Some(i);
                out[i] = rows[i].step == Step::Reword;
            }
            Step::Squash | Step::Fixup => {
                if let Some(b) = base {
                    out[b] = true;
                }
            }
            Step::Drop => {}
        }
    }
    out
}
