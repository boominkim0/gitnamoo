//! App-wide notices: short messages shown as toasts at the top right (under
//! the tab bar and toolbar), and kept in the list behind the bell next to 설정.

use std::time::Duration;

use gpui::{
    AnyElement, App, Global, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*, px, svg,
};

use crate::{icons, theme};

/// How long a toast stays up.
const INFO_FOR: Duration = Duration::from_secs(3);
const ERROR_FOR: Duration = Duration::from_secs(7);
/// Oldest entries are dropped beyond this.
const KEEP: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Info,
    Error,
}

#[derive(Clone)]
pub struct Notice {
    pub id: u64,
    pub kind: Kind,
    pub text: SharedString,
    /// The repository it came from, if any.
    pub source: Option<SharedString>,
    /// Unix seconds.
    pub at: i64,
}

#[derive(Default)]
pub struct Notices {
    /// Oldest first.
    log: Vec<Notice>,
    /// Ids currently shown as toasts.
    toasts: Vec<u64>,
    unread: usize,
    next: u64,
}

impl Global for Notices {}

pub fn init(cx: &mut App) {
    cx.set_global(Notices::default());
}

/// Show `text` as a toast and add it to the list.
pub fn push(kind: Kind, text: impl Into<SharedString>, source: Option<SharedString>, cx: &mut App) {
    let text = text.into();
    let id = cx.update_global(|n: &mut Notices, _| {
        // The same message again while its toast is up: show it once.
        if let Some(last) = n.log.last()
            && last.text == text
            && last.kind == kind
            && n.toasts.contains(&last.id)
        {
            n.toasts.retain(|t| *t != last.id);
        }
        n.next += 1;
        let id = n.next;
        n.log.push(Notice { id, kind, text, source, at: gitnamoo_core::date::now() });
        if n.log.len() > KEEP {
            let drop = n.log.len() - KEEP;
            n.log.drain(..drop);
        }
        n.toasts.push(id);
        n.unread += 1;
        id
    });
    let wait = if kind == Kind::Error { ERROR_FOR } else { INFO_FOR };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        cx.update(|cx| dismiss(id, cx));
    })
    .detach();
    cx.refresh_windows();
}

pub fn dismiss(id: u64, cx: &mut App) {
    let removed = cx.update_global(|n: &mut Notices, _| {
        let before = n.toasts.len();
        n.toasts.retain(|t| *t != id);
        before != n.toasts.len()
    });
    if removed {
        cx.refresh_windows();
    }
}

pub fn unread(cx: &App) -> usize {
    cx.try_global::<Notices>().map_or(0, |n| n.unread)
}

pub fn mark_read(cx: &mut App) {
    cx.update_global(|n: &mut Notices, _| n.unread = 0);
}

pub fn clear(cx: &mut App) {
    cx.update_global(|n: &mut Notices, _| {
        n.log.clear();
        n.toasts.clear();
        n.unread = 0;
    });
    cx.refresh_windows();
}

/// The notices whose toasts are up, oldest first.
pub fn toasts(cx: &App) -> Vec<Notice> {
    let Some(n) = cx.try_global::<Notices>() else { return Vec::new() };
    n.toasts.iter().filter_map(|id| n.log.iter().find(|x| x.id == *id).cloned()).collect()
}

/// Every kept notice, newest first.
pub fn history(cx: &App) -> Vec<Notice> {
    cx.try_global::<Notices>().map_or_else(Vec::new, |n| n.log.iter().rev().cloned().collect())
}

fn dot(kind: Kind) -> impl IntoElement {
    div().size(px(7.)).flex_shrink_0().rounded_full().bg(if kind == Kind::Error { theme::danger() } else { theme::accent() })
}

/// The card every toast uses (also the progress and undo toasts of a repository tab).
pub fn card(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .max_w(px(440.))
        .pl_3()
        .pr_1p5()
        .py(px(6.))
        .rounded_lg()
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .shadow_lg()
        .text_sm()
        .text_color(theme::text())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A small ✕ that closes a toast.
pub fn close_button(id: impl Into<gpui::ElementId>, on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static) -> impl IntoElement {
    div()
        .id(id)
        .size(px(22.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .child(svg().path(icons::CLOSE).size(px(11.)).text_color(theme::text_muted()))
        .on_click(on_click)
}

pub fn render_toast(n: &Notice) -> AnyElement {
    let id = n.id;
    card(SharedString::from(format!("toast-{id}")))
        .child(dot(n.kind))
        .child(div().min_w_0().whitespace_normal().child(n.text.clone()))
        .child(close_button(SharedString::from(format!("toast-close-{id}")), move |_, _, cx| dismiss(id, cx)))
        .into_any_element()
}

/// The list behind the bell button.
pub fn render_list(cx: &App, on_clear: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static) -> AnyElement {
    let items = history(cx);
    let now = gitnamoo_core::date::now();
    let header = div()
        .flex()
        .items_center()
        .px_3()
        .h(px(36.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(theme::border())
        .child(div().flex_1().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child("알림"))
        .when(!items.is_empty(), |d| {
            d.child(
                div()
                    .id("notices-clear")
                    .px_2()
                    .py(px(2.))
                    .rounded_md()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                    .child("모두 지우기")
                    .on_click(on_clear),
            )
        });
    let body = if items.is_empty() {
        div().p_6().flex().justify_center().text_sm().text_color(theme::text_muted()).child("알림이 없습니다").into_any_element()
    } else {
        div()
            .id("notices-list")
            .flex()
            .flex_col()
            .max_h(px(420.))
            .overflow_y_scroll()
            .children(items.into_iter().map(|n| {
                div()
                    .flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().pt(px(6.)).child(dot(n.kind)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_sm().whitespace_normal().child(n.text.clone()))
                            .child(
                                div().text_xs().text_color(theme::text_muted()).child(match &n.source {
                                    Some(s) => format!("{s} · {}", gitnamoo_core::date::format_list(n.at, now)),
                                    None => gitnamoo_core::date::format_list(n.at, now),
                                }),
                            ),
                    )
            }))
            .into_any_element()
    };
    div()
        .id("notices-panel")
        .w(px(360.))
        .flex()
        .flex_col()
        .rounded_lg()
        .border_1()
        .border_color(theme::border())
        .bg(theme::bg())
        .shadow_lg()
        .text_color(theme::text())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(body)
        .into_any_element()
}
