//! Window root: a tab bar in the title bar, one repository per tab.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Window, div, prelude::*, px,
};

use crate::picker::{Picked, Picker};
use crate::code_view::{CodeMode, CodeSpec, CodeView, OpenInTab};
use gpui::Focusable;
use crate::view::RepoView;
use crate::{CloseTab, NewTab, NextTab, OpenRepo, PrevTab, recent, theme};

pub const TAB_BAR_H: f32 = 38.0;
/// Room for the macOS traffic-light buttons.
const TRAFFIC_LIGHTS_W: f32 = 78.0;

#[allow(dead_code)] // Subscriptions are held only to keep them alive.
enum Tab {
    Picker(Entity<Picker>, Subscription),
    Repo(Entity<RepoView>, (Subscription, Subscription)),
    /// A single file opened from the commit inspector.
    Code(Entity<CodeView>),
}

/// Payload while a tab is being dragged; also renders the drag preview.
#[derive(Clone)]
struct DraggedTab {
    ix: usize,
    title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .text_sm()
            .bg(theme::bg())
            .border_1()
            .border_color(theme::accent())
            .shadow_md()
            .opacity(0.9)
            .child(self.title.clone())
    }
}

pub struct Workspace {
    focus: FocusHandle,
    tabs: Vec<Tab>,
    active: usize,
    tab_scroll: ScrollHandle,
}

impl Workspace {
    pub fn new(paths: Vec<PathBuf>, active: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { focus: cx.focus_handle(), tabs: Vec::new(), active: 0, tab_scroll: ScrollHandle::new() };
        if paths.is_empty() {
            this.push_picker(window, cx);
        } else {
            for p in paths {
                this.push_repo(p, window, cx);
            }
        }
        this.activate(active.min(this.tabs.len() - 1), window, cx);
        this
    }

    /// Open a file view as its own tab (replacing a lone empty new-tab screen).
    pub fn open_code(&mut self, spec: CodeSpec, mode: CodeMode, window: &mut Window, cx: &mut Context<Self>) {
        let code = cx.new(|cx| CodeView::new(true, cx).with_spec(spec, mode, cx));
        if self.tabs.len() == 1 && matches!(self.tabs[0], Tab::Picker(..)) {
            self.tabs[0] = Tab::Code(code);
        } else {
            self.tabs.push(Tab::Code(code));
        }
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn make_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let picker = cx.new(Picker::new);
        let sub = cx.subscribe_in(&picker, window, |this, picker, ev: &Picked, window, cx| {
            if let Some(ix) = this.tabs.iter().position(|t| matches!(t, Tab::Picker(p, _) if p == picker)) {
                let tab = this.make_repo(ev.0.clone(), window, cx);
                this.tabs[ix] = tab;
                this.activate(ix, window, cx);
            }
        });
        Tab::Picker(picker, sub)
    }

    fn make_repo(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let view = cx.new(|cx| RepoView::new(Some(path), window, cx));
        // Re-render tab titles when the repository finishes loading.
        let sub = cx.observe(&view, |_, _, cx| cx.notify());
        // "새 탭에서 보기": open the file next to the repository's tab.
        let open = cx.subscribe_in(&view, window, |this, view, ev: &OpenInTab, window, cx| {
            let (spec, mode) = (ev.0.clone(), ev.1);
            let code = cx.new(|cx| CodeView::new(true, cx).with_spec(spec, mode, cx));
            let at = this.tabs.iter().position(|t| matches!(t, Tab::Repo(v, _) if v == view)).map_or(this.tabs.len(), |i| i + 1);
            this.tabs.insert(at, Tab::Code(code));
            this.activate(at, window, cx);
        });
        Tab::Repo(view, (sub, open))
    }

    fn push_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.make_picker(window, cx);
        self.tabs.push(tab);
    }

    fn push_repo(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.make_repo(path, window, cx);
        self.tabs.push(tab);
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = ix;
        self.tab_scroll.scroll_to_item(ix);
        match &self.tabs[ix] {
            Tab::Picker(p, _) => {
                let p = p.clone();
                p.update(cx, |p, cx| p.focus_search(window, cx));
            }
            Tab::Repo(v, _) => {
                let v = v.clone();
                v.update(cx, |v, cx| v.focus(window, cx));
            }
            Tab::Code(v) => {
                let focus = v.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
        }
        let title = format!("{} — gitnamoo", self.title(ix, cx));
        window.set_window_title(&title);
        self.save_session(cx);
        cx.notify();
    }

    fn title(&self, ix: usize, cx: &Context<Self>) -> String {
        match &self.tabs[ix] {
            Tab::Picker(..) => "새 탭".into(),
            Tab::Repo(v, _) => v.read(cx).tab_title(),
            Tab::Code(v) => v.read(cx).spec().map(|s| s.title()).unwrap_or_else(|| "코드".into()),
        }
    }

    fn save_session(&self, cx: &Context<Self>) {
        let mut paths = Vec::new();
        let mut active = None;
        for (i, t) in self.tabs.iter().enumerate() {
            if let Tab::Repo(v, _) = t
                && let Some(p) = v.read(cx).path()
            {
                if i == self.active {
                    active = Some(paths.len());
                }
                paths.push(p.clone());
            }
        }
        recent::save_session(&paths, active);
    }

    fn close(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            self.push_picker(window, cx);
        }
        let next = if self.active > ix || self.active >= self.tabs.len() {
            self.active.saturating_sub(1)
        } else {
            self.active
        };
        self.activate(next.min(self.tabs.len() - 1), window, cx);
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        self.push_picker(window, cx);
        self.activate(self.tabs.len() - 1, window, cx);
    }

    fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        self.close(self.active, window, cx);
    }

    fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.activate((self.active + 1) % self.tabs.len(), window, cx);
    }

    fn prev_tab(&mut self, _: &PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.activate((self.active + self.tabs.len() - 1) % self.tabs.len(), window, cx);
    }

    /// ⌘O: pick a folder; it replaces the current tab if that is a new-tab screen.
    fn open_repo(&mut self, _: &OpenRepo, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.tabs[self.active], Tab::Picker(..)) {
            self.push_picker(window, cx);
            self.activate(self.tabs.len() - 1, window, cx);
        }
        if let Tab::Picker(p, _) = &self.tabs[self.active] {
            p.update(cx, |p, cx| p.choose_folder(cx));
        }
    }

    /// Move tab `from` to position `to`, keeping the same tab active.
    fn move_tab(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let active = self.active;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.activate(index_after_move(active, from, to), window, cx);
    }

    fn render_tab(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let active = ix == self.active;
        let busy = matches!(&self.tabs[ix], Tab::Repo(v, _) if v.read(cx).is_busy());
        let title = self.title(ix, cx);
        let drag_title: SharedString = title.clone().into();
        let group = SharedString::from(format!("tab-{ix}"));
        div()
            .id(("tab", ix))
            .group(group.clone())
            .h(px(28.))
            .flex_shrink_0()
            .min_w(px(110.))
            .max_w(px(220.))
            .pl_3()
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .rounded_md()
            .text_sm()
            .cursor_pointer()
            .when(active, |d| {
                d.bg(theme::bg()).border_1().border_color(theme::border()).font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |d| d.text_color(theme::text_muted()).hover(|s| s.bg(theme::hover())))
            .child(div().flex_1().min_w_0().truncate().child(if busy { format!("{title} …") } else { title }))
            .child(
                div()
                    .id(("close", ix))
                    .w(px(18.))
                    .h(px(18.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .when(!active, |d| d.invisible().group_hover(group, |s| s.visible()))
                    .hover(|s| s.bg(theme::border()))
                    .child("✕")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close(ix, window, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.activate(ix, window, cx)))
            // Drag a tab onto another to move it there.
            .on_drag(DraggedTab { ix, title: drag_title.clone() }, |t, _, _, cx| cx.new(|_| t.clone()))
            .drag_over::<DraggedTab>(move |s, d: &DraggedTab, _, _| {
                if d.ix == ix {
                    s
                } else if d.ix < ix {
                    s.border_r_2().border_color(theme::accent())
                } else {
                    s.border_l_2().border_color(theme::accent())
                }
            })
            .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| this.move_tab(d.ix, ix, window, cx)))
            .into_any_element()
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let drag = |id: &'static str| {
            div().id(id).h_full().on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                if ev.click_count >= 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
        };
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(TAB_BAR_H))
            .flex_shrink_0()
            .bg(theme::toolbar_bg())
            .border_b_1()
            .border_color(theme::border())
            .child(drag("drag-left").w(px(TRAFFIC_LIGHTS_W)).flex_shrink_0());
        // Tabs scroll sideways (mouse wheel too) when they don't fit.
        let mut tabs = div()
            .id("tabs")
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .h_full()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll);
        for ix in 0..self.tabs.len() {
            tabs = tabs.child(self.render_tab(ix, cx));
        }
        bar = bar.child(tabs);
        bar.child(
            div()
                .id("new-tab")
                .w(px(26.))
                .h(px(26.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_color(theme::text_muted())
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .child("+")
                .on_click(cx.listener(|this, _, window, cx| this.new_tab(&NewTab, window, cx))),
        )
        .child(drag("drag-right").flex_1().min_w(px(40.)))
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = match &self.tabs[self.active] {
            Tab::Picker(p, _) => p.clone().into_any_element(),
            Tab::Repo(v, _) => v.clone().into_any_element(),
            Tab::Code(v) => v.clone().into_any_element(),
        };
        div()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::prev_tab))
            .on_action(cx.listener(Self::open_repo))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::text())
            .child(self.render_tab_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// Where the tab at `active` ends up after moving `from` to `to`.
fn index_after_move(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && active <= to {
        active - 1
    } else if to <= active && active < from {
        active + 1
    } else {
        active
    }
}

#[cfg(test)]
mod tests {
    use super::index_after_move;

    /// Simulate on a vector and compare.
    #[test]
    fn active_tab_follows_reorder() {
        for n in 1..6usize {
            for from in 0..n {
                for to in 0..n {
                    for active in 0..n {
                        let mut v: Vec<usize> = (0..n).collect();
                        let t = v.remove(from);
                        v.insert(to, t);
                        let expected = v.iter().position(|&x| x == active).unwrap();
                        assert_eq!(index_after_move(active, from, to), expected, "n={n} from={from} to={to} active={active}");
                    }
                }
            }
        }
    }
}
