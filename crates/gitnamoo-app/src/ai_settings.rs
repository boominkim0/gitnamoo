//! "AI 도구" row in the settings dialog: pick an installed AI tool (or a custom
//! command, or off), and an optional model name.

use std::path::PathBuf;

use gitnamoo_core::ai::{self, Provider};
use gpui::{
    Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement,
    Styled, Subscription, Window, div, prelude::*, px,
};

use crate::ai_config::{self, Choice};
use crate::input::TextInput;
use crate::theme;

pub struct AiSettings {
    /// Installed tools; `None` while still looking.
    detected: Option<Vec<(Provider, Option<PathBuf>)>>,
    model: Entity<TextInput>,
    custom: Entity<TextInput>,
    _subs: Vec<Subscription>,
}

impl AiSettings {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let model = cx.new(|cx| TextInput::new("비우면 도구의 기본 모델", cx).with_text(&ai_config::model()));
        let custom = cx.new(|cx| TextInput::new("예: ollama run llama3", cx).with_text(&ai_config::custom()));
        let subs = vec![
            cx.observe(&model, |_, input, cx| ai_config::set_model(input.read(cx).text().trim())),
            cx.observe(&custom, |_, input, cx| ai_config::set_custom(input.read(cx).text().trim())),
        ];
        // Finding tools asks the login shell: keep it off the UI thread.
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { ai::detect() }).await;
            this.update(cx, |this, cx| {
                this.detected = Some(found);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Self { detected: None, model, custom, _subs: subs }
    }

    fn path_of(&self, p: Provider) -> Option<Option<PathBuf>> {
        self.detected.as_ref().map(|d| d.iter().find(|(q, _)| *q == p).and_then(|(_, path)| path.clone()))
    }

    /// The tool that would run now (`Auto` resolves to the first installed one).
    fn effective(&self) -> Option<Provider> {
        match ai_config::choice() {
            Choice::Off => None,
            Choice::Use(p) => Some(p),
            Choice::Auto => self.detected.as_ref()?.iter().find(|(_, path)| path.is_some()).map(|(p, _)| *p),
        }
    }
}

impl Render for AiSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choice = ai_config::choice();
        let effective = self.effective();
        let mut options = div().flex().flex_wrap().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(theme::toolbar_bg());
        let mut segment = |id: &'static str, label: &'static str, active: bool, enabled: bool, pick: Choice| {
            options = std::mem::replace(&mut options, div()).child(
                div()
                    .id(id)
                    .h(px(26.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .when(active, |d| d.bg(theme::bg()).text_color(theme::text()).font_weight(FontWeight::MEDIUM).shadow_sm())
                    .when(!active && enabled, |d| {
                        d.cursor_pointer().text_color(theme::text_muted()).hover(|s| s.text_color(theme::text()))
                    })
                    .when(!enabled, |d| d.text_color(theme::text_dim()))
                    .child(label)
                    .when(enabled, |d| {
                        d.on_click(cx.listener(move |_, _, _, cx| {
                            ai_config::set_choice(pick);
                            cx.notify();
                        }))
                    }),
            );
        };
        for p in Provider::ALL {
            // Undetected tools can't be picked (unless already chosen); still looking: allow.
            let installed = p == Provider::Custom || self.path_of(p).is_none_or(|path| path.is_some());
            let active = effective == Some(p);
            segment(p.id(), p.label(), active, installed || active, Choice::Use(p));
        }
        segment("ai-off", "끄기", choice == Choice::Off, true, Choice::Off);

        let note = |s: String| div().text_size(px(12.)).text_color(theme::text_muted()).whitespace_normal().child(s);
        let status = match (self.detected.is_some(), choice, effective) {
            (_, Choice::Off, _) => "AI 버튼을 모두 숨깁니다.".to_string(),
            (false, _, _) => "설치된 AI 도구를 찾는 중…".to_string(),
            (true, _, Some(Provider::Custom)) => "프롬프트를 표준 입력으로 받고 답을 표준 출력으로 내는 명령을 적어 주세요. 임시 폴더에서 실행되므로 저장소에는 파일이 생기지 않습니다.".to_string(),
            (true, c, Some(p)) => {
                let at = self.path_of(p).flatten().map(|path| { let s = path.display().to_string(); match crate::dirs::home().map(|h| h.display().to_string()) { Some(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]), _ => s } }).unwrap_or_else(|| "찾지 못함".into());
                let auto = if c == Choice::Auto { " (자동으로 골랐습니다)" } else { "" };
                format!("{}{auto}: {at}", p.label())
            }
            (true, _, None) => "설치된 AI 도구가 없습니다. 아래 명령으로 하나를 설치하거나 직접 명령을 쓰세요.".to_string(),
        };
        let missing: Vec<Provider> = self
            .detected
            .iter()
            .flatten()
            .filter(|(_, path)| path.is_none())
            .map(|(p, _)| *p)
            .collect();
        let field = |label: &'static str, input: Entity<TextInput>| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(44.)).flex_shrink_0().text_size(px(12.)).text_color(theme::text_muted()).child(label))
                .child(div().flex_1().min_w_0().child(input))
        };

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(1.))
            .min_w_0()
            .child(options)
            .child(note(status))
            .when(matches!(effective, Some(p) if p != Provider::Custom), |d| d.child(field("모델", self.model.clone())))
            .when(effective == Some(Provider::Custom), |d| d.child(field("명령", self.custom.clone())))
            .when(choice != Choice::Off && !missing.is_empty(), |d| {
                d.child(note(
                    missing
                        .iter()
                        .map(|p| format!("{} 설치: {}", p.label(), p.install_hint()))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ))
            })
            .when(choice != Choice::Off, |d| {
                d.child(note("API 키는 저장하지 않습니다. 각 도구에 로그인된 계정을 그대로 씁니다.".into()))
            })
    }
}
