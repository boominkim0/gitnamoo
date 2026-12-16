//! "AI에게 물어보기" in the error panel, for git errors `guide.rs` has no
//! explanation for. The answer is only shown; nothing is run.

use std::path::PathBuf;

use gitnamoo_core::ai::{self, Cancel};
use gitnamoo_core::ai_prompt;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px};

use crate::ai_config;
use crate::changes::small_button;
use crate::theme;

#[derive(Default)]
pub struct AiExplain {
    workdir: Option<PathBuf>,
    op: String,
    log: String,
    /// The error is one `guide.rs` doesn't know.
    unknown: bool,
    running: Option<Cancel>,
    answer: Option<String>,
    error: Option<String>,
}

impl AiExplain {
    pub fn new() -> Self {
        Self::default()
    }

    /// A new error is on screen.
    pub fn set_problem(&mut self, workdir: Option<PathBuf>, op: &str, log: &str, unknown: bool, cx: &mut Context<Self>) {
        if let Some(c) = self.running.take() {
            c.cancel();
        }
        *self = Self { workdir, op: op.to_string(), log: log.to_string(), unknown, ..Self::default() };
        cx.notify();
    }

    fn click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = self.running.take() {
            c.cancel();
            cx.notify();
            return;
        }
        ai_config::with_consent(window, cx, |this, cx| this.start(cx));
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        let (op, log) = (self.op.clone(), self.log.clone());
        self.error = None;
        self.answer = None;
        let cancel = ai_config::run(
            workdir,
            move |wd| Ok(ai_prompt::error_prompt(&op, &ai_prompt::command_for_op(&op), &log, &ai::repo_state(wd))),
            cx,
            |this, res, cx| {
                this.running = None;
                match res {
                    Ok(s) => this.answer = Some(s),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            },
        );
        self.running = Some(cancel);
        cx.notify();
    }
}

impl Render for AiExplain {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.unknown || !ai_config::enabled() {
            return div().into_any_element();
        }
        let label = if self.running.is_some() {
            "묻는 중… 취소"
        } else if self.answer.is_some() {
            "다시 물어보기"
        } else {
            "AI에게 물어보기"
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(small_button("ai-explain".into(), label, false, cx.listener(|this, _, window, cx| this.click(window, cx))))
                    .child(div().text_xs().text_color(theme::text_muted()).child("오류와 저장소 상태를 AI가 읽고 원인을 설명합니다.")),
            )
            .when_some(self.error.clone(), |d, e| d.child(div().text_xs().whitespace_normal().text_color(theme::danger()).child(e)))
            .when_some(self.answer.clone(), |d, a| {
                d.child(ai_config::answer_box("ai-explain-text", a, 260.)).child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("명령은 자동으로 실행하지 않습니다. 내용을 확인하고 직접 실행하세요."),
                )
            })
            .into_any_element()
    }
}
