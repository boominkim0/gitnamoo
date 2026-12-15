//! Right-hand terminal panel: tabs of shells opened in the repository folder.

use std::path::PathBuf;

use gpui::{
    Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
    rgb,
};

use crate::terminal::{BG, Session, Terminal};

pub struct TerminalPanel {
    workdir: PathBuf,
    tabs: Vec<(Entity<Terminal>, Subscription)>,
    active: usize,
    /// Number used for the next tab's default name.
    next_no: usize,
    names: Vec<usize>,
    error: Option<SharedString>,
}

impl TerminalPanel {
    pub fn new(workdir: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { workdir, tabs: Vec::new(), active: 0, next_no: 1, names: Vec::new(), error: None };
        this.add(window, cx);
        this
    }

    /// Open a new shell in the repository folder.
    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match Session::start(self.workdir.clone()) {
            Ok(session) => {
                let term = cx.new(|cx| Terminal::new(session, cx));
                // Re-render tab titles when the shell changes its title or exits.
                let sub = cx.observe(&term, |_, _, cx| cx.notify());
                self.tabs.push((term, sub));
                self.names.push(self.next_no);
                self.next_no += 1;
                self.active = self.tabs.len() - 1;
                self.error = None;
                self.focus_active(window, cx);
            }
            Err(e) => self.error = Some(format!("터미널을 열 수 없습니다: {e:#}").into()),
        }
        cx.notify();
    }

    pub fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((t, _)) = self.tabs.get(self.active) {
            let t = t.clone();
            t.update(cx, |t, cx| t.focus(window, cx));
        }
    }

    fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.tabs.len() {
            let _ = self.tabs.remove(ix);
            self.names.remove(ix);
            if self.active >= self.tabs.len() {
                self.active = self.tabs.len().saturating_sub(1);
            }
            self.focus_active(window, cx);
            cx.notify();
        }
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(32.))
            .px_2()
            .flex_shrink_0()
            .bg(rgb(0x2b2d30))
            .text_xs()
            .text_color(rgb(0xb0b3b8));
        for (ix, (t, _)) in self.tabs.iter().enumerate() {
            let active = ix == self.active;
            let term = t.read(cx);
            let name = if term.title.is_empty() { format!("터미널 {}", self.names[ix]) } else { term.title.to_string() };
            let group = SharedString::from(format!("tt-{ix}"));
            bar = bar.child(
                div()
                    .id(("term-tab", ix))
                    .group(group.clone())
                    .h(px(24.))
                    .max_w(px(180.))
                    .pl_2()
                    .pr_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(active, |d| d.bg(rgb(BG)).text_color(rgb(0xe6e6e6)).font_weight(FontWeight::SEMIBOLD))
                    .when(!active, |d| d.hover(|s| s.bg(rgb(0x35373b))))
                    .child(div().min_w_0().truncate().child(if term.exited { format!("{name} (종료)") } else { name }))
                    .child(
                        div()
                            .id(("term-close", ix))
                            .w(px(16.))
                            .h(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .when(!active, |d| d.invisible().group_hover(group, |s| s.visible()))
                            .hover(|s| s.bg(rgb(0x4a4d52)))
                            .child("✕")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close(ix, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active = ix;
                        this.focus_active(window, cx);
                        cx.notify();
                    })),
            );
        }
        bar = bar.child(
            div()
                .id("term-add")
                .w(px(24.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .hover(|s| s.bg(rgb(0x35373b)))
                .child("+")
                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
        );

        let body = match self.tabs.get(self.active) {
            Some((t, _)) => div().flex_1().min_h_0().child(t.clone()).into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(0x8b8e94))
                .child(self.error.clone().unwrap_or_else(|| "+ 를 눌러 터미널을 여세요".into()))
                .into_any_element(),
        };
        div().flex().flex_col().size_full().bg(rgb(BG)).child(bar).child(body)
    }
}
