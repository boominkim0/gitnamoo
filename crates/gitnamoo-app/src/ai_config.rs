//! AI settings (which tool, model, custom command, consent) and running one
//! request in the background with a cancel switch.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gitnamoo_core::ai::{self, AiConfig, Cancel, Provider};
use gitnamoo_core::ai_prompt;
use gpui::{Context, PromptLevel, Window};

use crate::recent;

/// Which AI tool the user picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Not chosen yet: use the first installed tool.
    Auto,
    Off,
    Use(Provider),
}

#[derive(Clone, Debug)]
struct Settings {
    choice: Choice,
    model: String,
    custom: String,
    consent: bool,
}

/// Settings are read from the layout file once and kept in memory (renders ask often).
static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Settings) -> R) -> R {
    let mut guard = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let s = guard.get_or_insert_with(|| {
        let l = recent::load_layout();
        let get = |k: &str| l.get(k).cloned().unwrap_or_default();
        let choice = match get("ai_provider").as_str() {
            "off" => Choice::Off,
            id => Provider::from_id(id).map_or(Choice::Auto, Choice::Use),
        };
        Settings { choice, model: get("ai_model"), custom: get("ai_custom"), consent: get("ai_consent") == "1" }
    });
    f(s)
}

pub fn choice() -> Choice {
    with(|s| s.choice)
}

pub fn set_choice(choice: Choice) {
    with(|s| s.choice = choice);
    let v = match choice {
        Choice::Auto => String::new(),
        Choice::Off => "off".into(),
        Choice::Use(p) => p.id().into(),
    };
    recent::save_layout(&[("ai_provider", v)]);
}

/// AI buttons are shown unless the user turned the feature off.
pub fn enabled() -> bool {
    choice() != Choice::Off
}

pub fn model() -> String {
    with(|s| s.model.clone())
}

pub fn set_model(model: &str) {
    if with(|s| std::mem::replace(&mut s.model, model.to_string()) != model) {
        recent::save_layout(&[("ai_model", model.to_string())]);
    }
}

pub fn custom() -> String {
    with(|s| s.custom.clone())
}

pub fn set_custom(command: &str) {
    if with(|s| std::mem::replace(&mut s.custom, command.to_string()) != command) {
        recent::save_layout(&[("ai_custom", command.to_string())]);
    }
}

/// The tool to run now. Slow the first time (finds installed tools): call off the UI thread.
fn resolve() -> anyhow::Result<AiConfig> {
    let provider = match choice() {
        Choice::Off => anyhow::bail!("AI 기능이 꺼져 있습니다. 설정에서 AI 도구를 골라 주세요."),
        Choice::Use(p) => p,
        Choice::Auto => match ai::detect().into_iter().find(|(_, path)| path.is_some()) {
            Some((p, _)) => p,
            None => anyhow::bail!(
                "설치된 AI 도구를 찾지 못했습니다. Claude Code, Codex, Gemini CLI 중 하나를 설치하거나 설정에서 직접 명령을 입력해 주세요."
            ),
        },
    };
    Ok(AiConfig { provider, model: model(), custom: custom() })
}

/// Ask once, the first time, before anything is sent to an AI tool; then run `then`.
pub fn with_consent<T: 'static>(
    window: &mut Window,
    cx: &mut Context<T>,
    then: impl FnOnce(&mut T, &mut Context<T>) + 'static,
) {
    if with(|s| s.consent) {
        cx.spawn(async move |this, cx| {
            this.update(cx, |t, cx| then(t, cx)).ok();
        })
        .detach();
        return;
    }
    let answer = window.prompt(
        PromptLevel::Info,
        "변경 내용이 고른 AI 도구로 전송됩니다",
        Some(
            "AI 기능을 쓰면 diff, 최근 커밋 메시지, 오류 내용이 설정에서 고른 AI 도구(Claude Code, Codex, Gemini 또는 직접 입력한 명령)로 전송됩니다. \
             gitnamoo는 API 키를 저장하지 않고, 각 도구에 로그인된 계정을 그대로 씁니다. 이 안내는 한 번만 나옵니다.",
        ),
        &["동의하고 계속", "취소"],
        cx,
    );
    cx.spawn(async move |this, cx| {
        if answer.await == Ok(0) {
            with(|s| s.consent = true);
            recent::save_layout(&[("ai_consent", "1".to_string())]);
            this.update(cx, |t, cx| then(t, cx)).ok();
        }
    })
    .detach();
}

/// Build a prompt with `build` (reads git) and ask the AI tool, both in the
/// background; `done` gets the answer or a message to show. Returns the
/// switch that cancels the request.
pub fn run<T: 'static>(
    workdir: PathBuf,
    build: impl FnOnce(&Path) -> anyhow::Result<String> + Send + 'static,
    cx: &mut Context<T>,
    done: impl FnOnce(&mut T, Result<String, String>, &mut Context<T>) + 'static,
) -> Cancel {
    let cancel = Cancel::new();
    let c = cancel.clone();
    cx.spawn(async move |this, cx| {
        let res = cx
            .background_executor()
            .spawn(async move {
                let cfg = resolve().map_err(|e| format!("{e:#}"))?;
                let prompt = build(&workdir).map_err(|e| format!("{e:#}"))?;
                if c.is_cancelled() {
                    return Err("취소했습니다.".to_string());
                }
                ai::ask(&cfg, &workdir, &prompt, &c).map_err(|e| ai_prompt::friendly_error(cfg.provider, &format!("{e:#}")))
            })
            .await;
        this.update(cx, |t, cx| done(t, res, cx)).ok();
    })
    .detach();
    cancel
}

/// A box showing an AI answer: selectable-looking plain text that wraps, scrolls
/// when long, with a copy button.
pub fn answer_box(id: &'static str, text: String, max_h: f32) -> impl gpui::IntoElement {
    use gpui::{ClipboardItem, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, px};

    use crate::theme;
    let copy = text.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .id(id)
                .max_h(px(max_h))
                .overflow_y_scroll()
                .p(px(10.))
                .rounded_md()
                .bg(theme::bg())
                .border_1()
                .border_color(theme::border())
                .text_size(px(12.))
                .text_color(theme::text_soft())
                .whitespace_normal()
                .child(text),
        )
        .child(
            div().flex().justify_end().child(crate::changes::small_button(
                format!("{id}-copy").into(),
                "복사",
                false,
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())),
            )),
        )
}
