//! The manual window: table of contents on the left, the entry on the right,
//! and a search box on top. Content lives in `help_content.rs`.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, FontWeight, Global, InteractiveElement, IntoElement, KeyBinding,
    MouseButton, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window, actions, div, prelude::*, px,
};

use crate::help_content::{self as content, Entry, Extra, Screen};
use crate::input::{EnterPressed, TextInput};
use crate::{scrollbar, theme};

actions!(gitnamoo, [ShowHelp, StartTour]);
actions!(help, [CloseHelp]);

pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new(sec!("/"), ShowHelp, None),
        KeyBinding::new("f1", ShowHelp, None),
        KeyBinding::new("escape", CloseHelp, Some("Help")),
    ]
}

/// The entry the next `ShowHelp` should open (set by `request`).
#[derive(Default)]
struct Pending(Option<&'static str>);

impl Global for Pending {}

/// Open the manual at entry `id` (e.g. "자세히 보기" in an error panel).
pub fn request(id: &'static str, window: &mut Window, cx: &mut App) {
    cx.default_global::<Pending>().0 = Some(id);
    window.dispatch_action(Box::new(ShowHelp), cx);
}

/// The entry asked for with `request`, once.
pub fn take_request(cx: &mut App) -> Option<&'static str> {
    cx.default_global::<Pending>().0.take()
}

/// Key labels bound to `action` (e.g. ["⇧⌘F"]), read from the live keymap.
pub fn keys_for(action: &str, cx: &App) -> Vec<String> {
    let Ok(action) = cx.build_action(action, None) else { return Vec::new() };
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut out: Vec<String> = Vec::new();
    for b in keymap.bindings_for_action(&*action) {
        let label: Vec<String> =
            b.keystrokes().iter().map(|k| content::key_label(k.inner(), cfg!(target_os = "macos"))).collect();
        let label = label.join(" ");
        if !out.contains(&label) {
            out.push(label);
        }
    }
    out
}

/// The "도움말" button at the right end of a repository's toolbar.
pub fn toolbar_button() -> impl IntoElement {
    div()
        .id("help-button")
        .relative()
        .ml_1()
        .h(px(30.))
        .px(px(8.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded_md()
        .text_sm()
        .text_color(theme::text_soft())
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .tooltip(|_, cx| crate::view::tooltip(if cfg!(target_os = "macos") { "도움말 (⌘/ 또는 F1)" } else { "도움말 (Ctrl+/ 또는 F1)" }, cx))
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(theme::text_soft())
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("?"),
        )
        .child("도움말")
        .child(crate::tour_view::anchor("help-button"))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowHelp), cx))
}

pub enum HelpEvent {
    Close,
    /// "이 화면 열기"
    Open(Screen),
}

pub struct HelpView {
    focus: FocusHandle,
    search: Entity<TextInput>,
    current: &'static Entry,
    /// Repository screens can be opened only from a repository tab.
    has_repo: bool,
    body_scroll: ScrollHandle,
    toc_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<HelpEvent> for HelpView {}

impl HelpView {
    pub fn new(topic: Option<&str>, has_repo: bool, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("도움말 검색", cx));
        let subs = vec![
            cx.observe(&search, |_, _, cx| cx.notify()),
            // Enter opens the first result.
            cx.subscribe(&search, |this, _, _: &EnterPressed, cx| {
                let q = this.search.read(cx).text().to_string();
                if let Some(e) = content::search(&q).first() {
                    this.current = e;
                    this.body_scroll.set_offset(Default::default());
                    cx.notify();
                }
            }),
        ];
        Self {
            focus: cx.focus_handle(),
            search,
            current: topic.and_then(content::find).unwrap_or_else(content::first),
            has_repo,
            body_scroll: ScrollHandle::new(),
            toc_scroll: ScrollHandle::new(),
            _subs: subs,
        }
    }

    /// Focus the search box (Esc still closes the window).
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let search = self.search.clone();
        search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn open(&mut self, e: &'static Entry, cx: &mut Context<Self>) {
        self.current = e;
        self.body_scroll.set_offset(Default::default());
        cx.notify();
    }

    fn close(&mut self, _: &CloseHelp, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(HelpEvent::Close);
    }

    fn toc_row(&self, e: &'static Entry, sub: Option<&'static str>, cx: &mut Context<Self>) -> impl IntoElement {
        let active = std::ptr::eq(e, self.current);
        div()
            .id(SharedString::from(format!("help-toc-{}", e.id)))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(14.))
            .when(active, |d| d.bg(theme::selection()).text_color(theme::text()).font_weight(FontWeight::MEDIUM))
            .when(!active, |d| d.text_color(theme::text_soft()).hover(|s| s.bg(theme::hover())))
            .child(div().truncate().child(e.title))
            .when_some(sub, |d, s| d.child(div().text_size(px(14.)).text_color(theme::text_muted()).truncate().child(s)))
            .on_click(cx.listener(move |this, _, _, cx| this.open(e, cx)))
    }

    fn render_toc(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).text().trim().to_string();
        let mut list = div()
            .id("help-toc")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(1.))
            .p(px(10.))
            .overflow_y_scroll()
            .track_scroll(&self.toc_scroll);
        if query.is_empty() {
            for (section, entries) in content::toc() {
                list = list.child(
                    div()
                        .px(px(10.))
                        .pt(px(10.))
                        .pb(px(3.))
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_muted())
                        .child(section.title),
                );
                for e in entries {
                    list = list.child(self.toc_row(e, None, cx));
                }
            }
        } else {
            let hits = content::search(&query);
            if hits.is_empty() {
                list = list.child(
                    div().p(px(10.)).text_size(px(14.)).text_color(theme::text_muted()).whitespace_normal().child("찾는 내용이 없습니다. 다른 낱말로 찾아보세요."),
                );
            }
            for e in hits {
                list = list.child(self.toc_row(e, content::section(e.section).map(|s| s.title), cx));
            }
        }
        div()
            .relative()
            .w(px(240.))
            .flex_shrink_0()
            .h_full()
            .bg(theme::sidebar_bg())
            .border_r_1()
            .border_color(theme::border())
            .child(list)
            .child(scrollbar::Scrollbar::vertical("help-toc-sb", self.toc_scroll.clone()))
    }

    fn render_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let e = self.current;
        let (paras, steps) = content::body(e);
        let text = |s: String| div().text_size(px(15.)).line_height(px(23.)).text_color(theme::text_soft()).whitespace_normal().child(s);
        let mut body = div()
            .id("help-body")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(28.))
            .py(px(22.))
            .overflow_y_scroll()
            .track_scroll(&self.body_scroll)
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(theme::text_muted())
                    .child(content::section(e.section).map_or("", |s| s.title)),
            )
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child(e.title));
        for p in paras {
            body = body.child(text(p));
        }
        if !steps.is_empty() {
            let mut list = div().flex().flex_col().gap(px(8.));
            for (i, s) in steps.into_iter().enumerate() {
                list = list.child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            div()
                                .size(px(22.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(theme::selection())
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::accent())
                                .child((i + 1).to_string()),
                        )
                        .child(div().flex_1().min_w_0().child(text(s))),
                );
            }
            body = body.child(list);
        }
        // Keys for this entry.
        let keys: Vec<String> = e.shortcuts.iter().flat_map(|a| keys_for(a, cx).into_iter().take(1)).collect();
        if !keys.is_empty() {
            let mut row = div().flex().flex_wrap().items_center().gap(px(6.)).child(
                div().text_size(px(14.)).text_color(theme::text_muted()).child("단축키"),
            );
            for k in keys {
                row = row.child(kbd(k));
            }
            body = body.child(row);
        }
        match e.extra {
            Extra::Glossary => body = body.child(glossary_table()),
            Extra::Shortcuts => body = body.child(shortcut_table(cx)),
            Extra::Guide { .. } | Extra::None => {}
        }
        if let Some(screen) = e.screen {
            let enabled = self.has_repo || !screen.needs_repo();
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pt(px(4.))
                    .child(
                        div()
                            .id("help-open-screen")
                            .h(px(32.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .bg(theme::accent())
                            .text_color(theme::on_accent())
                            .when(!enabled, |d| d.opacity(0.45))
                            .when(enabled, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.opacity(0.88))
                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(HelpEvent::Open(screen))))
                            })
                            .child(screen.button_label()),
                    )
                    .when(!enabled, |d| {
                        d.child(div().text_size(px(14.)).text_color(theme::text_muted()).child("저장소 탭에서 열 수 있습니다."))
                    }),
            );
        }
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(body)
            .child(scrollbar::Scrollbar::vertical("help-body-sb", self.body_scroll.clone()))
    }
}

fn kbd(label: String) -> impl IntoElement {
    div()
        .px(px(7.))
        .py(px(1.))
        .rounded(px(5.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::sidebar_bg())
        .font_family(theme::MONO)
        .text_size(px(14.))
        .text_color(theme::text())
        .child(label)
}

fn table_row(cells: Vec<gpui::AnyElement>, widths: &[f32], header: bool) -> impl IntoElement {
    let mut row = div().flex().items_start().py(px(7.)).border_b_1().border_color(theme::border());
    for (i, c) in cells.into_iter().enumerate() {
        let w = widths.get(i).copied();
        row = row.child(
            div()
                .when_some(w, |d, w| d.w(px(w)).flex_shrink_0())
                .when(w.is_none(), |d| d.flex_1().min_w_0())
                .pr(px(10.))
                .text_size(px(14.))
                .whitespace_normal()
                .when(header, |d| d.font_weight(FontWeight::SEMIBOLD).text_color(theme::text_muted()))
                .when(!header, |d| d.text_color(theme::text_soft()))
                .child(c),
        );
    }
    row
}

fn cell(s: impl Into<SharedString>) -> gpui::AnyElement {
    div().child(s.into()).into_any_element()
}

fn glossary_table() -> impl IntoElement {
    let widths = [190., 150.];
    let mut t = div().flex().flex_col().child(table_row(vec![cell("Git"), cell("gitnamoo"), cell("하는 일")], &widths, true));
    for [git, ours, what] in content::glossary() {
        t = t.child(table_row(
            vec![
                div().font_family(theme::MONO).child(git).into_any_element(),
                div().font_weight(FontWeight::MEDIUM).text_color(theme::text()).child(ours).into_any_element(),
                cell(what),
            ],
            &widths,
            false,
        ));
    }
    t
}

fn shortcut_table(cx: &App) -> impl IntoElement {
    let widths = [240.];
    let mut t = div().flex().flex_col().child(table_row(vec![cell("동작"), cell("단축키")], &widths, true));
    for (label, actions) in content::shortcut_rows() {
        let keys: Vec<String> = actions.iter().flat_map(|a| keys_for(a, cx)).collect();
        if keys.is_empty() {
            continue;
        }
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        for k in keys {
            chips = chips.child(kbd(k));
        }
        t = t.child(table_row(vec![cell(label), chips.into_any_element()], &widths, false));
    }
    t
}

impl Render for HelpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let w = (f32::from(vp.width) - 48.).clamp(320., 920.);
        let h = (f32::from(vp.height) - 80.).clamp(260., 660.);
        let card = div()
            .id("help-card")
            .track_focus(&self.focus)
            .key_context("Help")
            .on_action(cx.listener(Self::close))
            .w(px(w))
            .h(px(h))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(theme::bg())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .overflow_hidden()
            .text_color(theme::text())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .h(px(52.))
                    .px(px(16.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("도움말"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .max_w(px(360.))
                            .h(px(30.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::sidebar_bg())
                            .text_size(px(14.))
                            .child(self.search.clone()),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("help-close")
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(theme::text_muted())
                            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                            .child("✕")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(HelpEvent::Close))),
                    ),
            )
            .child(div().flex().flex_1().min_h_0().child(self.render_toc(cx)).child(self.render_body(cx)));
        div()
            .id("help-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::overlay())
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(HelpEvent::Close)))
            .child(card)
    }
}
