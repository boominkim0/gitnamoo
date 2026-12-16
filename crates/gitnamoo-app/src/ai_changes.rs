//! AI buttons under the commit message on the 작업사항 screen: write the commit
//! message from the staged diff, and summarize every uncommitted change.

use std::path::PathBuf;

use gitnamoo_core::ai::{self, Cancel};
use gitnamoo_core::ai_prompt;
use gpui::{
    AnyWindowHandle, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px,
};

use crate::ai_config;
use crate::changes::small_button;
use crate::input::TextInput;
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Message,
    Summary,
}

pub struct AiChanges {
    workdir: Option<PathBuf>,
    title: Entity<TextInput>,
    body: Entity<TextInput>,
    window: Option<AnyWindowHandle>,
    running: Option<(Kind, Cancel)>,
    summary: Option<String>,
    /// (is error, text) shown under the buttons.
    note: Option<(bool, String)>,
}

impl AiChanges {
    pub fn new(title: Entity<TextInput>, body: Entity<TextInput>) -> Self {
        Self { workdir: None, title, body, window: None, running: None, summary: None, note: None }
    }

    pub fn set_workdir(&mut self, workdir: PathBuf, cx: &mut Context<Self>) {
        if self.workdir.as_ref() != Some(&workdir) {
            self.cancel();
            self.summary = None;
            self.note = None;
            cx.notify();
        }
        self.workdir = Some(workdir);
    }

    fn cancel(&mut self) {
        if let Some((_, c)) = self.running.take() {
            c.cancel();
        }
    }

    fn click(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((k, c)) = &self.running {
            // The running button turns into "취소".
            if *k == kind {
                c.cancel();
            }
            return;
        }
        self.window = Some(window.window_handle());
        ai_config::with_consent(window, cx, move |this, cx| this.start(kind, cx));
    }

    fn start(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let Some(workdir) = self.workdir.clone() else { return };
        self.note = None;
        if kind == Kind::Summary {
            self.summary = None;
        }
        let cancel = match kind {
            Kind::Message => ai_config::run(
                workdir,
                |wd| {
                    let diff = ai::staged_diff(wd)?;
                    if diff.trim().is_empty() {
                        anyhow::bail!("준비된 변경 사항이 없습니다. 메시지를 쓸 파일을 먼저 준비해 주세요.");
                    }
                    Ok(ai_prompt::commit_message_prompt(&diff, &ai::recent_messages(wd, 15)))
                },
                cx,
                |this, res, cx| {
                    this.running = None;
                    match res {
                        Ok(message) => {
                            let (title, body) = ai_prompt::split_message(&message);
                            let (ti, bi) = (this.title.clone(), this.body.clone());
                            if let Some(h) = this.window {
                                h.update(cx, |_, window, cx| {
                                    ti.update(cx, |i, cx| i.set_text(&title, window, cx));
                                    bi.update(cx, |i, cx| i.set_text(&body, window, cx));
                                })
                                .ok();
                            }
                            this.note = Some((false, "AI가 쓴 메시지입니다. 확인하고 고친 뒤 커밋하세요.".into()));
                        }
                        Err(e) => this.note = Some((true, e)),
                    }
                    cx.notify();
                },
            ),
            Kind::Summary => ai_config::run(
                workdir,
                |wd| {
                    let diff = ai::all_changes_diff(wd)?;
                    if diff.trim().is_empty() {
                        anyhow::bail!("커밋하지 않은 변경 사항이 없습니다.");
                    }
                    Ok(ai_prompt::summary_prompt("아직 커밋하지 않은 변경 사항(준비 안 됨 + 준비됨)", &diff))
                },
                cx,
                |this, res, cx| {
                    this.running = None;
                    match res {
                        Ok(s) => this.summary = Some(s),
                        Err(e) => this.note = Some((true, e)),
                    }
                    cx.notify();
                },
            ),
        };
        self.running = Some((kind, cancel));
        cx.notify();
    }
}

impl Render for AiChanges {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !ai_config::enabled() {
            return div().into_any_element();
        }
        let running = self.running.as_ref().map(|(k, _)| *k);
        let mut buttons = div().flex().flex_wrap().items_center().gap(px(6.));
        for (kind, id, idle, busy) in [
            (Kind::Message, "ai-message", "AI로 메시지 쓰기", "쓰는 중… 취소"),
            (Kind::Summary, "ai-summary", "지금 변경 요약", "요약 중… 취소"),
        ] {
            let button = small_button(
                id.into(),
                if running == Some(kind) { busy } else { idle },
                running.is_some() && running != Some(kind),
                cx.listener(move |this, _, window, cx| this.click(kind, window, cx)),
            );
            buttons = match kind {
                Kind::Message => buttons.child(div().relative().child(button).child(crate::tour_view::anchor("ai-message"))),
                Kind::Summary => buttons.child(button),
            };
        }
        let summary = self.summary.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(buttons)
            .when_some(self.note.clone(), |d, (error, text)| {
                d.child(
                    div()
                        .text_xs()
                        .whitespace_normal()
                        .text_color(if error { theme::danger() } else { theme::text_muted() })
                        .child(text),
                )
            })
            .when_some(summary, |d, s| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(div().flex_1().text_xs().text_color(theme::text_muted()).child("AI 변경 요약"))
                                .child(small_button(
                                    "ai-summary-close".into(),
                                    "닫기",
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.summary = None;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(ai_config::answer_box("ai-summary-text", s, 160.)),
                )
            })
            .into_any_element()
    }
}
