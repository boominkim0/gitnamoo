//! First-run tour overlay: dims the window, spotlights one part of the screen
//! and shows a card next to it.
//!
//! Parts of the screen mark themselves with `anchor(id)`; the anchor records
//! its window bounds while painting, and the overlay reads them on the next
//! frame (it asks for that frame itself when a bounds changed).

use std::collections::HashMap;

use gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, FontWeight, Global, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement, Pixels, Render, StatefulInteractiveElement, Styled, Window, actions,
    canvas, div, prelude::*, px,
};

use crate::help_content::Screen;
use crate::tour_steps::{self, Progress, Rect, Step};
use crate::{recent, theme};

actions!(tour, [TourNext, TourPrev, TourSkip]);

pub fn key_bindings() -> Vec<KeyBinding> {
    let c = Some("Tour");
    vec![
        KeyBinding::new("right", TourNext, c),
        KeyBinding::new("enter", TourNext, c),
        KeyBinding::new("left", TourPrev, c),
        KeyBinding::new("escape", TourSkip, c),
    ]
}

/// Window bounds of every anchor, stamped with the frame that painted it.
#[derive(Default)]
struct Targets {
    frame: u64,
    /// Ask for another frame when an anchor moves (only while a tour is on).
    watching: bool,
    map: HashMap<&'static str, (u64, Bounds<Pixels>)>,
}

impl Global for Targets {}

/// Call once per frame from the window root's `render`.
pub fn begin_frame(cx: &mut App) {
    cx.default_global::<Targets>().frame += 1;
}

pub fn set_watching(on: bool, cx: &mut App) {
    cx.default_global::<Targets>().watching = on;
}

/// An invisible layer that records the bounds of its (relatively positioned) parent.
pub fn anchor(id: &'static str) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let t = cx.default_global::<Targets>();
            let frame = t.frame;
            let before = t.map.insert(id, (frame, bounds));
            if t.watching && before.map(|b| b.1) != Some(bounds) {
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Bounds painted in the previous or the current frame.
fn lookup(id: &str, cx: &App) -> Option<Bounds<Pixels>> {
    let t = cx.try_global::<Targets>()?;
    t.map.get(id).filter(|(f, _)| f + 1 >= t.frame).map(|(_, b)| *b)
}

/// Bounds painted in the current frame (only meaningful after the anchors painted).
fn lookup_now(id: &str, cx: &App) -> Option<Bounds<Pixels>> {
    let t = cx.try_global::<Targets>()?;
    t.map.get(id).filter(|(f, _)| *f == t.frame).map(|(_, b)| *b)
}

fn rect(b: Bounds<Pixels>) -> Rect {
    Rect { x: f32::from(b.origin.x), y: f32::from(b.origin.y), w: f32::from(b.size.width), h: f32::from(b.size.height) }
}

pub enum TourEvent {
    /// Show this screen for the current step.
    Show(Screen),
    /// Finished or skipped (already saved as seen).
    Done,
}

pub struct TourView {
    focus: FocusHandle,
    steps: Vec<&'static Step>,
    progress: Progress,
}

impl EventEmitter<TourEvent> for TourView {}

const CARD_W: f32 = 360.;
/// Rough card height, used only to place it.
const CARD_H: f32 = 210.;
const SPOT_PAD: f32 = 6.;

impl TourView {
    /// Callers check `tour_steps::steps()` is not empty first.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let steps = tour_steps::steps();
        let progress = Progress::new(steps.len()).unwrap_or(Progress { index: 0, len: 0 });
        Self { focus: cx.focus_handle(), steps, progress }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn step(&self) -> &'static Step {
        self.steps[self.progress.index]
    }

    /// The screen the current step wants (emitted when the step changes).
    pub fn current_screen(&self) -> Option<Screen> {
        self.step().screen
    }

    fn go(&mut self, p: Progress, cx: &mut Context<Self>) {
        let changed = p != self.progress;
        self.progress = p;
        if changed && let Some(s) = self.step().screen {
            cx.emit(TourEvent::Show(s));
        }
        cx.notify();
    }

    fn next(&mut self, _: &TourNext, _: &mut Window, cx: &mut Context<Self>) {
        match self.progress.next() {
            Some(p) => self.go(p, cx),
            None => self.finish(cx),
        }
    }

    fn prev(&mut self, _: &TourPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.go(self.progress.prev(), cx);
    }

    fn skip(&mut self, _: &TourSkip, _: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        recent::save_layout(&[(tour_steps::DONE_KEY, "1".to_string())]);
        cx.emit(TourEvent::Done);
    }
}

fn card_button(id: &'static str, label: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(14.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(14.))
        .cursor_pointer()
        .when(primary, |d| d.bg(theme::accent()).text_color(theme::on_accent()).font_weight(FontWeight::MEDIUM))
        .when(!primary, |d| d.text_color(theme::text_soft()).hover(|s| s.bg(theme::hover())))
        .child(label)
}

impl Render for TourView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.step();
        let vp = window.viewport_size();
        let win = (f32::from(vp.width), f32::from(vp.height));
        let target = step.target.and_then(|id| lookup(id, cx));
        let hole = target.map(|b| rect(b).padded_within(SPOT_PAD, win));
        let (cx0, cy0) = tour_steps::card_origin(hole, (CARD_W, CARD_H), win);
        let p = self.progress;

        // Dim enough that the spotlight clearly stands out on a dark screen too.
        let dim = if theme::is_dark() { gpui::rgba(0x000000a8) } else { gpui::rgba(0x1a1a1466) };
        let band = |x: f32, y: f32, w: f32, h: f32| {
            div().absolute().left(px(x)).top(px(y)).w(px(w.max(0.))).h(px(h.max(0.))).bg(dim)
        };
        let mut root = div()
            .id("tour")
            .track_focus(&self.focus)
            .key_context("Tour")
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::prev))
            .on_action(cx.listener(Self::skip))
            .absolute()
            .inset_0()
            // Everything under the overlay waits until the tour ends.
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus(window, cx)));
        root = match hole {
            Some(h) => root
                .child(dim_with_hole(h, dim))
                .child(
                    div()
                        .absolute()
                        .left(px(h.x))
                        .top(px(h.y))
                        .w(px(h.w))
                        .h(px(h.h))
                        .rounded(px(HOLE_R))
                        .border_2()
                        .border_color(theme::accent()),
                ),
            None => root.child(band(0., 0., win.0, win.1)),
        };

        let mut dots = div().flex().items_center().gap(px(5.));
        for i in 0..p.len {
            dots = dots.child(
                div().size(px(7.)).rounded_full().bg(if i == p.index { theme::accent() } else { theme::border() }),
            );
        }
        let card = div()
            .id("tour-card")
            .absolute()
            .left(px(cx0))
            .top(px(cy0))
            .w(px(CARD_W))
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(18.))
            .rounded(px(12.))
            .bg(theme::bg())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .text_color(theme::text())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(dots)
                    .child(div().text_size(px(14.)).text_color(theme::text_muted()).child(p.label())),
            )
            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(step.title))
            .child(div().text_size(px(14.)).line_height(px(21.)).text_color(theme::text_soft()).whitespace_normal().child(step.body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(4.))
                    .child(card_button("tour-skip", "건너뛰기", false).on_click(cx.listener(|this, _, w, cx| this.skip(&TourSkip, w, cx))))
                    .child(div().flex_1())
                    .when(!p.is_first(), |d| {
                        d.child(card_button("tour-prev", "이전", false).on_click(cx.listener(|this, _, w, cx| this.prev(&TourPrev, w, cx))))
                    })
                    .child(
                        card_button("tour-next", if p.is_last() { "마치기" } else { "다음" }, true)
                            .on_click(cx.listener(|this, _, w, cx| this.next(&TourNext, w, cx))),
                    ),
            );

        // The overlay paints after the screen, so the anchors are fresh here:
        // if the spotlight used old bounds, draw once more.
        let used = target;
        let id = step.target;
        let check = canvas(
            move |_, window, cx| {
                if let Some(id) = id
                    && lookup_now(id, cx) != used
                {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        root.child(card).child(check)
    }
}

/// Corner radius of the spotlight (its ring and the hole in the dimming).
const HOLE_R: f32 = 8.0;

/// The dimming over the whole window with a rounded hole at `h`, painted as one
/// even-odd path so the hole's corners match the ring (no light slivers).
fn dim_with_hole(h: Rect, dim: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            use gpui::{PathBuilder, point};
            let o = bounds.origin;
            let at = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
            let (w, hh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let mut b = PathBuilder::fill();
            // The window.
            b.move_to(at(0., 0.));
            b.line_to(at(w, 0.));
            b.line_to(at(w, hh));
            b.line_to(at(0., hh));
            b.close();
            // The hole: a rounded rectangle (quarter circles as cubics).
            let r = HOLE_R.min(h.w / 2.).min(h.h / 2.);
            let k = r * 0.5523;
            let (x0, y0, x1, y1) = (h.x, h.y, h.right(), h.bottom());
            b.move_to(at(x0 + r, y0));
            b.line_to(at(x1 - r, y0));
            b.cubic_bezier_to(at(x1, y0 + r), at(x1 - r + k, y0), at(x1, y0 + r - k));
            b.line_to(at(x1, y1 - r));
            b.cubic_bezier_to(at(x1 - r, y1), at(x1, y1 - r + k), at(x1 - r + k, y1));
            b.line_to(at(x0 + r, y1));
            b.cubic_bezier_to(at(x0, y1 - r), at(x0 + r - k, y1), at(x0, y1 - r + k));
            b.line_to(at(x0, y0 + r));
            b.cubic_bezier_to(at(x0 + r, y0), at(x0, y0 + r - k), at(x0 + r - k, y0));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, dim);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
