//! "마지막 커밋 고치기" (amend) under the commit message box.

use gitnamoo_core::stage_parts;
use gpui::{
    Context, EntityInputHandler, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    Window, div, prelude::*, px,
};

use super::ChangesView;
use crate::input::TextInput;
use crate::theme;

/// Split a commit message into the summary line and the description.
fn split_message(message: &str) -> (String, String) {
    match message.split_once('\n') {
        Some((summary, rest)) => (summary.to_string(), rest.trim_start_matches(['\n', '\r']).trim_end().to_string()),
        None => (message.to_string(), String::new()),
    }
}

fn set_text(input: &gpui::Entity<TextInput>, text: &str, window: &mut Window, cx: &mut gpui::App) {
    input.update(cx, |i, cx| {
        i.reset(window, cx);
        if !text.is_empty() {
            i.replace_text_in_range(None, text, window, cx);
        }
    });
}

impl ChangesView {
    pub(super) fn amend_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.amend;
        let check = div()
            .size(px(14.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(if on { theme::accent() } else { theme::border() })
            .bg(if on { theme::accent() } else { theme::bg() })
            .when(on, |d| d.child(div().size(px(6.)).rounded(px(1.)).bg(theme::on_accent())));
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id("amend-toggle")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_xs()
                    .text_color(theme::text_soft())
                    .when(!self.busy, |d| {
                        d.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.toggle_amend(window, cx)))
                    })
                    .child(check)
                    .child("마지막 커밋 고치기 (amend)"),
            )
            .when(on && self.amend_pushed, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .bg(theme::warn_bg())
                        .text_color(theme::warn_fg())
                        .text_xs()
                        .child("이미 올린 커밋입니다. 고치면 원격과 기록이 달라져 강제로 올리기(force push)가 필요합니다."),
                )
            })
    }

    fn toggle_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.amend {
            self.amend = false;
            self.amend_pushed = false;
            let (title, body) = self.amend_saved.take().unwrap_or_default();
            set_text(&self.title.clone(), &title, window, cx);
            set_text(&self.body.clone(), &body, window, cx);
            cx.notify();
            return;
        }
        let Some(workdir) = self.workdir.clone() else { return };
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    stage_parts::last_commit_message(&workdir).map(|m| (m, stage_parts::head_is_pushed(&workdir)))
                })
                .await;
            window_handle
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        match res {
                            Ok((message, pushed)) => {
                                let (title, body) = (this.title.clone(), this.body.clone());
                                this.amend_saved =
                                    Some((title.read(cx).text().to_string(), body.read(cx).text().to_string()));
                                this.amend = true;
                                this.amend_pushed = pushed;
                                let (summary, description) = split_message(&message);
                                set_text(&title, &summary, window, cx);
                                set_text(&body, &description, window, cx);
                            }
                            Err(_) => this.error = Some("고칠 커밋이 없습니다".into()),
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::split_message;

    #[test]
    fn splits_summary_and_body() {
        assert_eq!(split_message("one"), ("one".into(), String::new()));
        assert_eq!(split_message("one\n\ntwo\nthree"), ("one".into(), "two\nthree".into()));
        assert_eq!(split_message("one\ntwo"), ("one".into(), "two".into()));
    }
}
