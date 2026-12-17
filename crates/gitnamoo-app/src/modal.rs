//! One frame for every modal: a dimmed backdrop (click it to close), a card
//! that always fits inside the window, a header with the title and a close
//! icon, a body that scrolls when it is taller than the window, and an
//! optional footer for the buttons. Esc closes a modal; each view routes its
//! Esc action to the modal it shows.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::*, px, svg,
};

use crate::{icons, theme};

pub type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// Space kept between a modal and the window edge.
const MARGIN: f32 = 24.0;

/// The ✕ in a modal's header (also used by bars that close with Esc).
pub fn close_icon(id: impl Into<ElementId>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    div()
        .id(id)
        .size(px(28.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(|_, cx| crate::view::tooltip("닫기 (Esc)", cx))
        .child(svg().path(icons::CLOSE).size(px(13.)).text_color(theme::text_muted()))
        .on_click(on_click)
}

/// A footer button: the main action is `primary`.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .px_3()
        .py(px(5.))
        .rounded_md()
        .text_sm()
        .border_1()
        .cursor_pointer()
        .when(primary, |d| d.bg(theme::accent()).border_color(theme::accent()).text_color(theme::on_accent()).font_weight(FontWeight::MEDIUM))
        .when(!primary, |d| d.bg(theme::bg()).border_color(theme::border()).text_color(theme::text()))
        .hover(|s| s.opacity(0.88))
        .child(label.into())
        .on_click(on_click)
}

pub struct Modal {
    id: &'static str,
    title: AnyElement,
    subtitle: Option<SharedString>,
    /// `None`: fill the window (minus the margin).
    width: Option<f32>,
    body: AnyElement,
    /// The body scrolls inside the modal (off for bodies that scroll themselves).
    scroll_body: bool,
    footer: Option<AnyElement>,
    on_close: OnClose,
    priority: usize,
}

impl Modal {
    /// A dialog of `width` px, as tall as its content but never taller than the window.
    pub fn dialog(id: &'static str, title: impl IntoElement, width: f32, body: impl IntoElement, on_close: OnClose) -> Self {
        Self {
            id,
            title: title.into_any_element(),
            subtitle: None,
            width: Some(width),
            body: body.into_any_element(),
            scroll_body: true,
            footer: None,
            on_close,
            priority: 2,
        }
    }

    /// A panel that fills the window; its body manages its own scrolling.
    pub fn panel(id: &'static str, title: impl IntoElement, body: impl IntoElement, on_close: OnClose) -> Self {
        Self { width: None, scroll_body: false, priority: 1, ..Self::dialog(id, title, 0.0, body, on_close) }
    }

    pub fn subtitle(mut self, s: impl Into<SharedString>) -> Self {
        let s = s.into();
        self.subtitle = (!s.is_empty()).then_some(s);
        self
    }

    pub fn footer(mut self, f: impl IntoElement) -> Self {
        self.footer = Some(f.into_any_element());
        self
    }

    pub fn render(self) -> AnyElement {
        let Modal { id, title, subtitle, width, body, scroll_body, footer, on_close, priority } = self;
        let close = on_close.clone();
        let header = div()
            .flex()
            .items_start()
            .gap_3()
            .pl_5()
            .pr_3()
            .pt_3()
            .pb_3()
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pt(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .children(subtitle.map(|s| div().text_xs().text_color(theme::text_muted()).whitespace_normal().child(s))),
            )
            .child(close_icon(SharedString::from(format!("{id}-close")), move |_, w, cx| close(w, cx)));
        let body = if scroll_body {
            div()
                .id(SharedString::from(format!("{id}-body")))
                .flex_shrink_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_5()
                .py_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(body)
                .into_any_element()
        } else {
            div().flex_1().min_h_0().child(body).into_any_element()
        };
        let card = div()
            .id(id)
            .flex()
            .flex_col()
            .max_w_full()
            .max_h_full()
            .map(|d| match width {
                Some(w) => d.w(px(w)),
                None => d.size_full(),
            })
            .rounded_lg()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .text_color(theme::text())
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .children(footer.map(|f| {
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .px_5()
                    .py_3()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(theme::border())
                    .bg(theme::sidebar_bg())
                    .child(f)
            }));
        gpui::deferred(
            div()
                .id(SharedString::from(format!("{id}-backdrop")))
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p(px(MARGIN))
                .bg(theme::overlay_strong())
                .occlude()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| on_close(w, cx))
                .child(card),
        )
        .with_priority(priority)
        .into_any_element()
    }
}
