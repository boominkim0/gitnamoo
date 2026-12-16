//! "자동 새로고침" setting: follow changes made outside the app (terminal,
//! editor, AI agents) while a repository tab is open.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{AnyElement, App, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div, prelude::*, px};

use crate::{recent, theme};

/// 0 = not read yet, 1 = on, 2 = off.
static AUTO_REFRESH: AtomicU8 = AtomicU8::new(0);

pub fn auto_refresh() -> bool {
    match AUTO_REFRESH.load(Ordering::Relaxed) {
        0 => {
            let on = recent::load_layout().get("auto_refresh").map(String::as_str) != Some("off");
            AUTO_REFRESH.store(if on { 1 } else { 2 }, Ordering::Relaxed);
            on
        }
        v => v == 1,
    }
}

fn set_auto_refresh(on: bool, cx: &mut App) {
    AUTO_REFRESH.store(if on { 1 } else { 2 }, Ordering::Relaxed);
    recent::save_layout(&[("auto_refresh", if on { "on" } else { "off" }.to_string())]);
    cx.refresh_windows();
}

/// A row of the settings dialog (same look as the theme row).
pub fn settings_row() -> AnyElement {
    let on = auto_refresh();
    let mut toggle = div().flex().self_start().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(theme::toolbar_bg());
    for (label, value) in [("켜기", true), ("끄기", false)] {
        let active = value == on;
        toggle = toggle.child(
            div()
                .id(if value { "auto-refresh-on" } else { "auto-refresh-off" })
                .h(px(26.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .when(active, |d| d.bg(theme::bg()).text_color(theme::text()).font_weight(FontWeight::MEDIUM).shadow_sm())
                .when(!active, |d| d.text_color(theme::text_muted()).hover(|s| s.text_color(theme::text())))
                .child(label)
                .on_click(move |_, _, cx| set_auto_refresh(value, cx)),
        );
    }
    div()
        .flex()
        .items_start()
        .gap(px(16.))
        .py(px(14.))
        .border_t_1()
        .border_color(theme::border())
        .child(div().w(px(84.)).flex_shrink_0().pt(px(3.)).text_color(theme::text_muted()).child("자동 새로고침"))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .min_w_0()
                .child(toggle)
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child("터미널이나 AI 에이전트가 만든 커밋·브랜치·파일 변경을 몇 초 안에 화면에 반영합니다."),
                ),
        )
        .into_any_element()
}
