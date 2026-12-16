//! "AI 요약" in the commit inspector's 정보 tab: a short Korean summary of the
//! selected commit, cached per commit while the tab is open.

use std::collections::HashMap;
use std::path::PathBuf;

use gitnamoo_core::ObjectId;
use gitnamoo_core::ai::{self, Cancel};
use gitnamoo_core::ai_prompt;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px};

use crate::ai_config;
use crate::changes::small_button;
use crate::theme;

#[derive(Default)]
pub struct AiSummary {
    workdir: Option<PathBuf>,
    commit: Option<ObjectId>,
    cache: HashMap<ObjectId, String>,
    running: Option<(ObjectId, Cancel)>,
    error: Option<(ObjectId, String)>,
}

impl AiSummary {
    pub fn new() -> Self {
        Self::default()
    }

    /// The inspector now shows `id` from the repository at `workdir`.
    pub fn set_commit(&mut self, workdir: PathBuf, id: ObjectId, cx: &mut Context<Self>) {
        if self.workdir.as_ref() != Some(&workdir) {
            if let Some((_, c)) = self.running.take() {
                c.cancel();
            }
            self.cache.clear();
            self.error = None;
        }
        self.workdir = Some(workdir);
        self.commit = Some(id);
        cx.notify();
    }

    fn click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.commit else { return };
        if let Some((rid, c)) = &self.running {
            if *rid == id {
                c.cancel();
                return;
            }
            // Only one request at a time: the newer commit wins.
            c.cancel();
        }
        ai_config::with_consent(window, cx, move |this, cx| this.start(id, cx));
    }

    fn start(&mut self, id: ObjectId, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        self.error = None;
        let cancel = ai_config::run(
            workdir,
            move |wd| {
                let diff = ai::commit_diff(wd, &id.to_string())?;
                Ok(ai_prompt::summary_prompt(&format!("커밋 {}", id.to_hex_with_len(7)), &diff))
            },
            cx,
            move |this, res, cx| {
                if this.running.as_ref().map(|(r, _)| *r) == Some(id) {
                    this.running = None;
                }
                match res {
                    Ok(s) => {
                        this.cache.insert(id, s);
                    }
                    Err(e) => this.error = Some((id, e)),
                }
                cx.notify();
            },
        );
        self.running = Some((id, cancel));
        cx.notify();
    }
}

impl Render for AiSummary {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(id) = self.commit.filter(|_| ai_config::enabled()) else { return div().into_any_element() };
        let running = self.running.as_ref().is_some_and(|(r, _)| *r == id);
        let cached = self.cache.get(&id).cloned();
        let label = if running {
            "요약 중… 취소"
        } else if cached.is_some() {
            "다시 요약"
        } else {
            "AI 요약"
        };
        let error = self.error.as_ref().filter(|(e, _)| *e == id).map(|(_, m)| m.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(small_button("ai-commit-summary".into(), label, false, cx.listener(|this, _, window, cx| this.click(window, cx))))
                    .when(cached.is_none() && !running, |d| {
                        d.child(div().text_xs().text_color(theme::text_muted()).child("이 커밋의 변경을 AI가 3~6줄로 요약합니다."))
                    }),
            )
            .when_some(error, |d, e| d.child(div().text_xs().whitespace_normal().text_color(theme::danger()).child(e)))
            .when_some(cached, |d, s| d.child(ai_config::answer_box("ai-commit-summary-text", s, 220.)))
            .into_any_element()
    }
}
