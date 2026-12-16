//! New-version notice and the network settings shown in the settings window.
//!
//! Once a day (when enabled) the latest release tag is read from the GitHub
//! API and compared with this build's version. The result is cached in the
//! layout file so the notice survives restarts without asking again.
//! Only a plain GET to api.github.com is made; nothing about the user is sent.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{AnyElement, App, Global, IntoElement, ParentElement, Styled, div, prelude::*, px};

use crate::{avatars, icons, recent, theme};

const LATEST_URL: &str = "https://api.github.com/repos/boominkim0/gitnamoo/releases/latest";
const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Default)]
struct UpdateCheck {
    enabled: bool,
    /// (tag, release page) of a newer version.
    newer: Option<(String, String)>,
}

impl Global for UpdateCheck {}

pub fn init(cx: &mut App) {
    let layout = recent::load_layout();
    let enabled = layout.get("update_check").map(String::as_str) != Some("off");
    let newer = match (layout.get("update_latest"), layout.get("update_url")) {
        (Some(tag), Some(url)) if is_newer(tag, env!("CARGO_PKG_VERSION")) => Some((tag.clone(), url.clone())),
        _ => None,
    };
    cx.set_global(UpdateCheck { enabled, newer });
    let last: u64 = layout.get("update_checked").and_then(|v| v.parse().ok()).unwrap_or(0);
    if enabled && now().saturating_sub(last) >= CHECK_EVERY.as_secs() {
        check(cx);
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn check(cx: &mut App) {
    let task = cx.background_executor().spawn(async { fetch_latest() });
    cx.spawn(async move |cx| {
        let Some((tag, url)) = task.await else { return };
        recent::save_layout(&[("update_checked", now().to_string()), ("update_latest", tag.clone()), ("update_url", url.clone())]);
        cx.update(|cx| {
            let mut state = cx.global::<UpdateCheck>().clone();
            state.newer = is_newer(&tag, env!("CARGO_PKG_VERSION")).then_some((tag, url));
            cx.set_global(state);
            cx.refresh_windows();
        });
    })
    .detach();
}

fn fetch_latest() -> Option<(String, String)> {
    let mut resp = ureq::get(LATEST_URL)
        .header("User-Agent", "gitnamoo")
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .call()
        .ok()?;
    let body = resp.body_mut().with_config().limit(1024 * 1024).read_to_string().ok()?;
    let tag = json_string(&body, "tag_name")?;
    let url = json_string(&body, "html_url").unwrap_or_else(|| "https://github.com/boominkim0/gitnamoo/releases/latest".into());
    Some((tag, url))
}

/// Value of the first `"key": "..."` in a JSON text (enough for the release API).
fn json_string(body: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let rest = &body[body.find(&needle)? + needle.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// `v0.2.0` vs `0.1.9`: numeric parts compared in order, pre-release suffix ignored.
fn is_newer(tag: &str, current: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parts(tag), parts(current));
    let n = a.len().max(b.len());
    let get = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    (0..n).map(|i| get(&a, i).cmp(&get(&b, i))).find(|o| o.is_ne()) == Some(std::cmp::Ordering::Greater)
}

fn state(cx: &App) -> Option<&UpdateCheck> {
    cx.try_global::<UpdateCheck>()
}

/// Small dot on the settings button when a new version is out.
pub fn dot(cx: &App) -> Option<AnyElement> {
    state(cx)?.newer.as_ref()?;
    Some(div().absolute().top(px(3.)).right(px(4.)).size(px(7.)).rounded_full().bg(theme::accent()).into_any_element())
}

fn switch(id: &'static str, on: bool, label: &'static str, detail: &'static str, toggle: impl Fn(&mut App) + 'static) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_start()
        .gap(px(10.))
        .cursor_pointer()
        .child(
            div()
                .mt(px(1.))
                .w(px(30.))
                .h(px(18.))
                .flex_shrink_0()
                .p(px(2.))
                .flex()
                .when(on, |d| d.justify_end())
                .rounded_full()
                .bg(if on { theme::accent() } else { theme::border() })
                .child(div().size(px(14.)).rounded_full().bg(theme::bg()).shadow_sm()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w_0()
                .child(div().text_color(theme::text()).child(label))
                .child(div().text_size(px(12.)).text_color(theme::text_muted()).child(detail)),
        )
        .on_click(move |_, _, cx| toggle(cx))
}

/// The existing Gravatar setting (same as the 저장소 menu item), shown in settings.
pub fn gravatar_setting(cx: &App) -> impl IntoElement {
    switch(
        "settings-gravatar",
        avatars::enabled(cx),
        "작성자 사진 가져오기 (gravatar.com)",
        "끄면 gravatar.com에 아무 요청도 보내지 않고 이름 첫 글자로 표시합니다.",
        avatars::toggle,
    )
}

/// New-version button (when one is out) and the daily check switch.
pub fn update_settings(cx: &App) -> impl IntoElement {
    let s = state(cx).cloned().unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .when_some(s.newer.clone(), |d, (tag, url)| {
            d.child(
                div()
                    .id("settings-new-version")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .self_start()
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .bg(theme::accent())
                    .text_color(theme::on_accent())
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .child(gpui::svg().path(icons::OPEN_TAB).size(px(13.)).text_color(theme::on_accent()))
                    .child(format!("새 버전 {tag} 받기"))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
        })
        .child(switch(
            "settings-update-check",
            s.enabled,
            "새 버전 알림",
            "하루에 한 번 GitHub 에서 최신 버전을 확인합니다.",
            |cx| {
                let mut s = cx.global::<UpdateCheck>().clone();
                s.enabled = !s.enabled;
                recent::save_layout(&[("update_check", if s.enabled { "on" } else { "off" }.to_string())]);
                if !s.enabled {
                    s.newer = None;
                }
                let turned_on = s.enabled;
                cx.set_global(s);
                if turned_on {
                    check(cx);
                }
                cx.refresh_windows();
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("v1.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0-beta", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
    }

    #[test]
    fn reads_release_json() {
        let body = r#"{"url":"x","html_url": "https://github.com/a/b/releases/tag/v0.2.0","tag_name" : "v0.2.0","name":"say \"hi\""}"#;
        assert_eq!(json_string(body, "tag_name").as_deref(), Some("v0.2.0"));
        assert_eq!(json_string(body, "html_url").as_deref(), Some("https://github.com/a/b/releases/tag/v0.2.0"));
        assert_eq!(json_string(body, "name").as_deref(), Some("say \"hi\""));
        assert_eq!(json_string(body, "missing"), None);
    }
}
