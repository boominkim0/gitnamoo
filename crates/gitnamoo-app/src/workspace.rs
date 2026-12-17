//! Window root: a tab bar in the title bar, one repository per tab.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Window, div, prelude::*, px,
};

use crate::picker::{Picked, PickedMany, Picker};
use crate::code_view::{CodeMode, CodeSpec, CodeView, GoToCommit, OpenInTab};
use crate::commit_tab::{CommitTab, OpenCommit};
use gpui::Focusable;
use crate::view::{OpenRepoTab, RepoView};
use crate::help_content::Screen;
use crate::help_view::{HelpEvent, HelpView, ShowHelp, StartTour};
use crate::tour_view::{TourEvent, TourView};
use crate::{tour_steps, tour_view};
use crate::{CloseSettings, CloseTab, NewTab, NextTab, OpenRepo, OpenSettings, PrevTab, icons, recent, theme, update_check};
use crate::{SelectTab1, SelectTab2, SelectTab3, SelectTab4, SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9};

pub const TAB_BAR_H: f32 = 38.0;
/// Height of a repository tab's toolbar (see `RepoView::render_toolbar`).
const REPO_TOOLBAR_H: f32 = 44.0;
/// Space between the toasts and the window's edges.
const TOAST_MARGIN: f32 = 12.0;
/// Room for the macOS traffic-light buttons (other systems keep their own title bar).
const TRAFFIC_LIGHTS_W: f32 = if cfg!(target_os = "macos") { 78.0 } else { 8.0 };

#[allow(dead_code)] // Subscriptions are held only to keep them alive.
enum Tab {
    Picker(Entity<Picker>, (Subscription, Subscription)),
    Repo(Entity<RepoView>, (Subscription, Subscription, Subscription, Subscription)),
    /// A single file opened from the commit inspector or 작업사항.
    Code(Entity<CodeView>, (Subscription, Subscription, Subscription)),
    /// One commit opened from 파일 이력 ("커밋 정보 보기").
    Commit(Entity<CommitTab>, Subscription),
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
    /// Focus for the settings dialog while it is open (Esc closes it).
    settings: Option<FocusHandle>,
    tabs: Vec<Tab>,
    active: usize,
    tab_scroll: ScrollHandle,
    /// Scroll position of the settings card body.
    settings_scroll: ScrollHandle,
    /// The manual, while it is open.
    help: Option<(Entity<HelpView>, Subscription)>,
    /// The first-run tour, while it runs.
    tour: Option<(Entity<TourView>, Subscription)>,
    /// The tour was finished or skipped before (never starts by itself again).
    tour_seen: bool,
    /// The notice list behind the bell button is open.
    notices_open: bool,
}

impl Workspace {
    pub fn new(paths: Vec<PathBuf>, active: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tour_seen = !tour_steps::should_auto_start(recent::load_layout().get(tour_steps::DONE_KEY).map(String::as_str), true);
        let mut this = Self {
            focus: cx.focus_handle(),
            settings: None,
            notices_open: false,
            tabs: Vec::new(),
            active: 0,
            tab_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            help: None,
            tour: None,
            tour_seen,
        };
        // Follow the system's light/dark switch when the theme is "시스템".
        cx.observe_window_appearance(window, |_, window, _| window.refresh()).detach();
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
        let tab = self.make_code_tab(spec, mode, window, cx);
        if self.tabs.len() == 1 && matches!(self.tabs[0], Tab::Picker(..)) {
            self.tabs[0] = tab;
        } else {
            self.tabs.push(tab);
        }
        self.activate(self.tabs.len() - 1, window, cx);
    }

    /// A code tab. Its 파일 이력 can open further tabs, and "커밋 목록에서 보기"
    /// goes to the repository's tab.
    fn make_code_tab(&mut self, spec: CodeSpec, mode: CodeMode, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let code = cx.new(|cx| CodeView::new(true, cx).with_file_tools().with_spec(spec, mode, cx));
        let open = cx.subscribe_in(&code, window, |this, _, ev: &OpenInTab, window, cx| {
            this.open_code(ev.0.clone(), ev.1, window, cx);
        });
        let go = cx.subscribe_in(&code, window, |this, _, ev: &GoToCommit, window, cx| {
            let Some(ix) = this.repo_tab_of(&ev.0, cx) else { return };
            this.activate(ix, window, cx);
            if let Tab::Repo(v, _) = &this.tabs[ix] {
                let id = ev.1;
                v.update(cx, |v, cx| v.show_commit_in_list(id, cx));
            }
        });
        let commit = cx.subscribe_in(&code, window, |this, _, ev: &OpenCommit, window, cx| {
            this.open_commit(ev.0.clone(), ev.1, window, cx);
        });
        Tab::Code(code, (open, go, commit))
    }

    /// "커밋 정보 보기": the commit in a new tab after the current one.
    fn open_commit(&mut self, workdir: PathBuf, id: gitnamoo_core::ObjectId, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| CommitTab::new(workdir, id, cx));
        // Its code view's "새 탭에서 보기".
        let open = cx.subscribe_in(&view, window, |this, _, ev: &OpenInTab, window, cx| {
            this.open_code(ev.0.clone(), ev.1, window, cx);
        });
        // Re-render the tab title when the commit has loaded.
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        let at = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(at, Tab::Commit(view, open));
        self.activate(at, window, cx);
    }

    fn make_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let picker = cx.new(Picker::new);
        let sub = cx.subscribe_in(&picker, window, |this, picker, ev: &Picked, window, cx| {
            if let Some(ix) = this.tabs.iter().position(|t| matches!(t, Tab::Picker(p, _) if p == picker)) {
                // Already open: go to that tab and drop this new-tab screen.
                if let Some(open) = this.repo_tab_of(&ev.0, cx) {
                    this.tabs.remove(ix);
                    this.activate(if open > ix { open - 1 } else { open }, window, cx);
                    return;
                }
                let tab = this.make_repo(ev.0.clone(), window, cx);
                this.tabs[ix] = tab;
                this.activate(ix, window, cx);
            }
        });
        // Several repositories picked at once: the first replaces the new-tab
        // screen, the rest open right after it.
        let many = cx.subscribe_in(&picker, window, |this, picker, ev: &PickedMany, window, cx| {
            let Some(ix) = this.tabs.iter().position(|t| matches!(t, Tab::Picker(p, _) if p == picker)) else { return };
            let mut first = true;
            let mut at = ix;
            let mut already = None;
            for path in ev.0.clone() {
                if let Some(open) = this.repo_tab_of(&path, cx) {
                    already.get_or_insert(open);
                    continue;
                }
                let tab = this.make_repo(path, window, cx);
                if first {
                    this.tabs[ix] = tab;
                    first = false;
                } else {
                    at += 1;
                    this.tabs.insert(at, tab);
                }
            }
            if !first {
                this.activate(ix, window, cx);
            } else if let Some(open) = already {
                // Everything picked was already open.
                this.tabs.remove(ix);
                this.activate(if open > ix { open - 1 } else { open }, window, cx);
            }
        });
        Tab::Picker(picker, (sub, many))
    }

    fn make_repo(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let view = cx.new(|cx| RepoView::new(Some(path), window, cx));
        // Re-render tab titles when the repository finishes loading.
        let sub = cx.observe(&view, |_, _, cx| cx.notify());
        // "새 탭에서 보기": open the file next to the repository's tab.
        let open = cx.subscribe_in(&view, window, |this, view, ev: &OpenInTab, window, cx| {
            let (spec, mode) = (ev.0.clone(), ev.1);
            let tab = this.make_code_tab(spec, mode, window, cx);
            let at = this.tabs.iter().position(|t| matches!(t, Tab::Repo(v, _) if v == view)).map_or(this.tabs.len(), |i| i + 1);
            this.tabs.insert(at, tab);
            this.activate(at, window, cx);
        });
        // A worktree clicked in the sidebar: its own tab next to this one.
        let open_repo = cx.subscribe_in(&view, window, |this, view, ev: &OpenRepoTab, window, cx| {
            let at = this.tabs.iter().position(|t| matches!(t, Tab::Repo(v, _) if v == view)).map_or(this.tabs.len(), |i| i + 1);
            this.open_repo_tab(ev.0.clone(), at, window, cx);
        });
        let commit = cx.subscribe_in(&view, window, |this, _, ev: &OpenCommit, window, cx| {
            this.open_commit(ev.0.clone(), ev.1, window, cx);
        });
        Tab::Repo(view, (sub, open, open_repo, commit))
    }

    /// Index of the open repository tab for `path`, comparing real paths.
    fn repo_tab_of(&self, path: &std::path::Path, cx: &gpui::App) -> Option<usize> {
        let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let want = canon(path);
        self.tabs.iter().position(|t| match t {
            Tab::Repo(v, _) => v.read(cx).path().is_some_and(|p| canon(p) == want),
            _ => false,
        })
    }

    /// Switch to the tab of `path` if one is open, otherwise open it at `at`.
    fn open_repo_tab(&mut self, path: PathBuf, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ix = match self.repo_tab_of(&path, cx) {
            Some(ix) => ix,
            None => {
                let tab = self.make_repo(path, window, cx);
                let at = at.min(self.tabs.len());
                self.tabs.insert(at, tab);
                at
            }
        };
        self.activate(ix, window, cx);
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
            Tab::Code(v, _) => {
                let focus = v.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
            Tab::Commit(v, _) => {
                let focus = v.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
        }
        // Background tabs check for outside changes less often and mark them with a dot.
        let repos: Vec<(usize, Entity<RepoView>)> =
            self.tabs.iter().enumerate().filter_map(|(i, t)| if let Tab::Repo(v, _) = t { Some((i, v.clone())) } else { None }).collect();
        for (i, v) in repos {
            v.update(cx, |v, cx| v.set_tab_active(i == ix, cx));
        }
        // First time a repository is on screen: show the tour once it has drawn.
        if !self.tour_seen && self.tour.is_none() && matches!(self.tabs[ix], Tab::Repo(..)) {
            self.tour_seen = true;
            cx.defer_in(window, |this, window, cx| this.start_tour(window, cx));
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
            Tab::Code(v, _) => v.read(cx).spec().map(|s| s.title()).unwrap_or_else(|| "코드".into()),
            Tab::Commit(v, _) => v.read(cx).title(),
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

    /// ⌘1~⌘8: that tab (or the last one); ⌘9: the last tab, as in browsers.
    fn select_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.tabs.len().saturating_sub(1);
        let ix = if n >= 9 { last } else { (n - 1).min(last) };
        if ix != self.active {
            self.activate(ix, window, cx);
        }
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
        let (outside, changes) = match &self.tabs[ix] {
            Tab::Repo(v, _) => v.read(cx).tab_badge(),
            _ => (false, 0),
        };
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
            .when(outside, |d| d.child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(theme::accent())))
            .child(div().flex_1().min_w_0().truncate().child(if busy { format!("{title} …") } else { title }))
            .when(changes > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .h(px(16.))
                        .min_w(px(16.))
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_soft())
                        .bg(theme::toolbar_bg())
                        .border_1()
                        .border_color(theme::border())
                        .child(changes.to_string()),
                )
            })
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
        .child({
            let unread = crate::notices::unread(cx);
            div()
                .id("notices-button")
                .relative()
                .w(px(28.))
                .h(px(26.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .when(self.notices_open, |d| d.bg(theme::selection()))
                .hover(|s| s.bg(theme::hover()))
                .tooltip(|_, cx| crate::view::tooltip("알림", cx))
                .child(gpui::svg().path(icons::BELL).size(px(16.)).text_color(theme::text_soft()))
                .when(unread > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .right(px(0.))
                            .min_w(px(14.))
                            .h(px(14.))
                            .px(px(3.))
                            .rounded_full()
                            .bg(theme::accent())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::on_accent())
                            .child(if unread > 99 { "99+".to_string() } else { unread.to_string() }),
                    )
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.notices_open = !this.notices_open;
                    crate::notices::mark_read(cx);
                    cx.notify();
                }))
        })
        .child(
            div()
                .id("settings-button")
                .relative()
                .w(px(28.))
                .h(px(26.))
                .mr(px(8.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .when(self.settings.is_some(), |d| d.bg(theme::selection()))
                .hover(|s| s.bg(theme::hover()))
                .tooltip(|_, cx| crate::view::tooltip(if cfg!(target_os = "macos") { "설정 (⌘,)" } else { "설정 (Ctrl+,)" }, cx))
                .child(gpui::svg().path(icons::SETTINGS).size(px(16.)).text_color(theme::text_soft()))
                .children(update_check::dot(cx))
                .child(tour_view::anchor("settings-button"))
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(&OpenSettings, window, cx))),
        )
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.settings = Some(focus);
        cx.notify();
    }

    /// ⌘/ · F1: open the manual (at the entry `help_view::request` asked for), or close it.
    fn show_help(&mut self, _: &ShowHelp, window: &mut Window, cx: &mut Context<Self>) {
        let topic = crate::help_view::take_request(cx);
        // The tour covers the window; it mentions the manual at its last step.
        if self.tour.is_some() {
            return;
        }
        if self.help.is_some() && topic.is_none() {
            self.close_help(window, cx);
            return;
        }
        self.settings = None;
        let has_repo = matches!(self.tabs[self.active], Tab::Repo(..));
        let help = cx.new(|cx| HelpView::new(topic, has_repo, cx));
        let sub = cx.subscribe_in(&help, window, |this, _, ev: &HelpEvent, window, cx| match ev {
            HelpEvent::Close => this.close_help(window, cx),
            HelpEvent::Open(screen) => {
                this.close_help(window, cx);
                this.show_screen(*screen, window, cx);
            }
        });
        help.update(cx, |h, cx| h.focus(window, cx));
        self.help = Some((help, sub));
        cx.notify();
    }

    fn close_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.help.take().is_some() {
            self.activate(self.active, window, cx);
        }
    }

    fn start_tour_action(&mut self, _: &StartTour, window: &mut Window, cx: &mut Context<Self>) {
        self.start_tour(window, cx);
    }

    /// Run the coach-mark tour on a repository tab.
    fn start_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self.help = None;
        if !matches!(self.tabs[self.active], Tab::Repo(..))
            && let Some(ix) = self.tabs.iter().position(|t| matches!(t, Tab::Repo(..)))
        {
            self.activate(ix, window, cx);
        }
        if tour_steps::steps().is_empty() {
            return;
        }
        let tour = cx.new(TourView::new);
        let sub = cx.subscribe_in(&tour, window, |this, tour, ev: &TourEvent, window, cx| match ev {
            TourEvent::Show(screen) => {
                this.show_screen(*screen, window, cx);
                tour.update(cx, |t, cx| t.focus(window, cx));
            }
            TourEvent::Done => {
                this.tour = None;
                tour_view::set_watching(false, cx);
                this.activate(this.active, window, cx);
            }
        });
        tour_view::set_watching(true, cx);
        if let Some(screen) = tour.read(cx).current_screen() {
            self.show_screen(screen, window, cx);
        }
        tour.update(cx, |t, cx| t.focus(window, cx));
        self.tour = Some((tour, sub));
        cx.notify();
    }

    /// Go to a screen for the manual's "이 화면 열기" or a tour step.
    fn show_screen(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        match screen {
            Screen::Settings => self.open_settings(&OpenSettings, window, cx),
            Screen::NewTab => self.new_tab(&NewTab, window, cx),
            Screen::Tour => self.start_tour(window, cx),
            Screen::Changes | Screen::Commits | Screen::Terminal => {
                if let Tab::Repo(v, _) = &self.tabs[self.active] {
                    let v = v.clone();
                    v.update(cx, |v, cx| v.show_screen(screen, window, cx));
                }
            }
        }
    }

    /// Esc: close the settings dialog, or the notice list.
    fn close_settings(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.notices_open {
            self.notices_open = false;
            cx.notify();
        } else if self.settings.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focus = self.settings.clone()?;
        let current = theme::mode(cx);
        let row = |label: &'static str| {
            div()
                .flex()
                .items_start()
                .gap(px(16.))
                .py(px(14.))
                .border_t_1()
                .border_color(theme::border())
                .child(div().w(px(84.)).flex_shrink_0().pt(px(3.)).text_color(theme::text_muted()).child(label))
        };

        let mut modes = div().flex().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(theme::toolbar_bg());
        for m in theme::Mode::ALL {
            let active = m == current;
            modes = modes.child(
                div()
                    .id(m.label())
                    .h(px(26.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme::bg()).text_color(theme::text()).font_weight(FontWeight::MEDIUM).shadow_sm())
                    .when(!active, |d| d.text_color(theme::text_muted()).hover(|s| s.text_color(theme::text())))
                    .child(m.label())
                    .on_click(move |_, _, cx| theme::set_mode(m, cx)),
            );
        }

        let card = div()
            .id("settings-card")
            .track_focus(&focus)
            .key_context("Settings")
            .on_action(cx.listener(Self::close_settings))
            .w(px(460.))
            .max_h_full()
            .flex()
            .flex_col()
            .px(px(22.))
            .pt(px(18.))
            .pb(px(8.))
            .rounded(px(12.))
            .bg(theme::bg())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .text_size(px(13.))
            .text_color(theme::text())
            // Clicks inside the card don't reach the backdrop.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // Same header as every other modal: the title, and the close icon in the top-right corner.
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .mt(px(-6.))
                    .mr(px(-10.))
                    .mb(px(14.))
                    .child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("설정"))
                    .child(crate::modal::close_icon(
                        "settings-close",
                        cx.listener(|this, _, window, cx| this.close_settings(&CloseSettings, window, cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .pb(px(16.))
                    .child(icons::logo_img(52.).border_1().border_color(theme::border()))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("gitnamoo"))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme::text_muted())
                                    .child(format!("버전 {} · 한국어로 쓰는 가벼운 Git 클라이언트", env!("CARGO_PKG_VERSION"))),
                            ),
                    )
            )
            .child({
                // The rows scroll inside the card; the title and close button stay put.
                let body = div()
                    .id("settings-body")
                    .flex()
                    .flex_col()
                    .flex_shrink_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_scroll)
                    .pr(px(14.))
                    .child(row("테마").child(modes))
            .child(row("사진").child(div().flex_1().min_w_0().child(update_check::gravatar_setting(cx))))
            .child(crate::agents_settings::settings_row())
            .child(
                row("업데이트").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .pt(px(3.))
                        .flex_1()
                        .min_w_0()
                        .child(update_check::update_settings(cx))
                        .child(
                            div()
                                .text_color(theme::text_soft())
                                .child("새 버전은 GitHub 페이지에서 받을 수 있습니다. 받은 앱으로 바꿔 넣으면 업데이트됩니다."),
                        )
                        .child(
                            div()
                                .id("settings-releases")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .self_start()
                                .h(px(28.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(theme::border())
                                .bg(theme::sidebar_bg())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::hover()))
                                .child(gpui::svg().path(icons::OPEN_TAB).size(px(13.)).text_color(theme::accent()))
                                .child(div().text_color(theme::text()).child("GitHub에서 새 버전 받기"))
                                .on_click(|_, _, cx| cx.open_url(RELEASES_URL)),
                        )
                        .child(div().text_size(px(12.)).text_color(theme::text_muted()).child(RELEASES_URL.trim_start_matches("https://"))),
                ),
            )
            .child(
                row("도움말").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .pt(px(1.))
                        .child(settings_link("settings-help", "설명서 열기", cx.listener(|this, _, window, cx| this.show_help(&ShowHelp, window, cx))))
                        .child(settings_link("settings-tour", "튜토리얼 다시 보기", cx.listener(|this, _, window, cx| this.start_tour(window, cx)))),
                ),
            );
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink_1()
                    .min_h_0()
                    .child(body)
                    .child(crate::scrollbar::Scrollbar::vertical("settings-sb", self.settings_scroll.clone()))
            });

        Some(
            gpui::deferred(
                div()
                    .id("settings-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .bg(theme::overlay())
                    .occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_settings(&CloseSettings, window, cx)))
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

/// A bordered button in the settings card.
fn settings_link(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::sidebar_bg())
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .text_color(theme::text())
        .child(label)
        .on_click(on_click)
}

/// Where new versions are published.
const RELEASES_URL: &str = "https://github.com/boominkim0/gitnamoo/releases";

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::sync(window, cx);
        tour_view::begin_frame(cx);
        let body: AnyElement = match &self.tabs[self.active] {
            Tab::Picker(p, _) => p.clone().into_any_element(),
            Tab::Repo(v, _) => v.clone().into_any_element(),
            Tab::Code(v, _) => v.clone().into_any_element(),
            Tab::Commit(v, _) => v.clone().into_any_element(),
        };
        div()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(|this, _: &SelectTab1, w, cx| this.select_tab(1, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, w, cx| this.select_tab(2, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, w, cx| this.select_tab(3, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, w, cx| this.select_tab(4, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, w, cx| this.select_tab(5, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, w, cx| this.select_tab(6, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, w, cx| this.select_tab(7, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, w, cx| this.select_tab(8, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab9, w, cx| this.select_tab(9, w, cx)))
            .on_action(cx.listener(Self::prev_tab))
            .on_action(cx.listener(Self::open_repo))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::show_help))
            .on_action(cx.listener(Self::start_tour_action))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::text())
            .child(self.render_tab_bar(cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(self.render_toasts(cx))
            .children(self.render_notices_panel(cx))
            .children(self.render_settings(cx))
            .children(self.help.as_ref().map(|(h, _)| gpui::deferred(h.clone()).with_priority(3)))
            .children(self.tour.as_ref().map(|(t, _)| gpui::deferred(t.clone()).with_priority(4)))
    }
}

impl Workspace {
    /// Toasts in the tab bar, just left of the bell: the active tab's progress/undo, then notices.
    fn render_toasts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut items: Vec<AnyElement> = match &self.tabs[self.active] {
            Tab::Repo(v, _) => v.update(cx, |v, cx| v.render_tab_toasts(cx)),
            _ => Vec::new(),
        };
        items.extend(crate::notices::toasts(cx).iter().map(crate::notices::render_toast));
        // Top-right corner of the content, under the tab bar and (in a repository
        // tab) its toolbar, so no button is covered.
        let toolbar = if matches!(self.tabs[self.active], Tab::Repo(..)) { REPO_TOOLBAR_H } else { 0. };
        gpui::deferred(
            div()
                .absolute()
                .top(px(TAB_BAR_H + toolbar + TOAST_MARGIN))
                .right(px(TOAST_MARGIN + 4.))
                .flex()
                .flex_col()
                .items_end()
                .gap_2()
                .children(items),
        )
        .with_priority(2)
    }

    /// The bell's list, under the button; a click elsewhere closes it.
    fn render_notices_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.notices_open {
            return None;
        }
        let panel = crate::notices::render_list(cx, |_, _, cx| crate::notices::clear(cx));
        Some(
            gpui::deferred(
                div()
                    .id("notices-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.notices_open = false;
                            cx.notify();
                        }),
                    )
                    .child(div().absolute().top(px(TAB_BAR_H - 2.)).right(px(44.)).child(panel)),
            )
            .with_priority(3)
            .into_any_element(),
        )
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
