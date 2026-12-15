//! Overlay scrollbars for any scrollable div or uniform list (gpui draws none).
//!
//! macOS-like: a thin rounded thumb that is only drawn when there is something
//! to scroll, darkens and widens on hover/drag, can be dragged, and pages by
//! one screen when the track is clicked. Put it as the last child of a
//! `relative()` wrapper around the scroll container:
//!
//! ```ignore
//! div().relative().child(list.track_scroll(&h)).child(Scrollbar::vertical("id", base(&h)))
//! ```

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Axis, Bounds, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Position, ScrollHandle, Style, UniformListScrollHandle, Window,
    point, px, quad, size,
};

/// Width of the hit area; the visible thumb is thinner.
const HIT: f32 = 12.0;
const THIN: f32 = 6.0;
const WIDE: f32 = 8.0;
const MIN_THUMB: f32 = 28.0;

/// The scroll state of a uniform list.
pub fn base(handle: &UniformListScrollHandle) -> ScrollHandle {
    handle.0.borrow().base_handle.clone()
}

#[derive(Default)]
struct DragState {
    /// Pointer offset from the thumb start while dragging.
    grab: Cell<Option<f32>>,
    hovered: Cell<bool>,
}

pub struct Scrollbar {
    id: ElementId,
    handle: ScrollHandle,
    axis: Axis,
}

impl Scrollbar {
    pub fn vertical(id: impl Into<ElementId>, handle: ScrollHandle) -> Self {
        Self { id: id.into(), handle, axis: Axis::Vertical }
    }

    pub fn horizontal(id: impl Into<ElementId>, handle: ScrollHandle) -> Self {
        Self { id: id.into(), handle, axis: Axis::Horizontal }
    }
}

/// Thumb geometry along the axis, relative to the track start.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geom {
    track: f32,
    thumb_start: f32,
    thumb_len: f32,
    max: f32,
}

fn geometry(track: f32, max: f32, scrolled: f32) -> Option<Geom> {
    if track <= 0.0 || max <= 0.5 {
        return None;
    }
    let thumb_len = (track * track / (track + max)).max(MIN_THUMB).min(track);
    let scrolled = scrolled.clamp(0.0, max);
    let thumb_start = scrolled / max * (track - thumb_len);
    Some(Geom { track, thumb_start, thumb_len, max })
}

fn along(axis: Axis, p: Point<Pixels>) -> f32 {
    f32::from(match axis {
        Axis::Vertical => p.y,
        Axis::Horizontal => p.x,
    })
}

fn current(handle: &ScrollHandle, axis: Axis) -> (f32, f32) {
    let max = along(axis, handle.max_offset()).abs();
    let scrolled = -along(axis, handle.offset());
    (max, scrolled)
}

fn set_scrolled(handle: &ScrollHandle, axis: Axis, value: f32) {
    let o = handle.offset();
    handle.set_offset(match axis {
        Axis::Vertical => point(o.x, px(-value)),
        Axis::Horizontal => point(px(-value), o.y),
    });
}

impl Element for Scrollbar {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        match self.axis {
            Axis::Vertical => {
                style.inset.top = px(0.).into();
                style.inset.bottom = px(0.).into();
                style.inset.right = px(0.).into();
                style.size.width = px(HIT).into();
            }
            Axis::Horizontal => {
                style.inset.left = px(0.).into();
                style.inset.right = px(0.).into();
                style.inset.bottom = px(0.).into();
                style.size.height = px(HIT).into();
            }
        }
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Option<Hitbox> {
        let (max, _) = current(&self.handle, self.axis);
        (max > 0.5).then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        _: &mut App,
    ) {
        let Some(hitbox) = hitbox.clone() else { return };
        let Some(global_id) = global_id else { return };
        let axis = self.axis;
        let handle = self.handle.clone();
        let track_origin = along(axis, bounds.origin);
        let track_len = f32::from(match axis {
            Axis::Vertical => bounds.size.height,
            Axis::Horizontal => bounds.size.width,
        });
        let (max, scrolled) = current(&handle, axis);
        let Some(g) = geometry(track_len, max, scrolled) else { return };

        let state: Rc<DragState> = window.with_element_state(global_id, |s: Option<Rc<DragState>>, _| {
            let s = s.unwrap_or_default();
            (s.clone(), s)
        });
        let active = state.grab.get().is_some();
        let hovered = hitbox.is_hovered(window);
        let thick = if hovered || active { WIDE } else { THIN };
        let alpha = if active { 0.55 } else if hovered { 0.42 } else { 0.26 };
        let color = gpui::hsla(0., 0., if crate::theme::is_dark() { 1. } else { 0. }, alpha);
        let (origin, sz) = match axis {
            Axis::Vertical => (
                point(bounds.right() - px(thick + 2.), bounds.top() + px(g.thumb_start + 2.)),
                size(px(thick), px((g.thumb_len - 4.).max(8.))),
            ),
            Axis::Horizontal => (
                point(bounds.left() + px(g.thumb_start + 2.), bounds.bottom() - px(thick + 2.)),
                size(px((g.thumb_len - 4.).max(8.)), px(thick)),
            ),
        };
        window.paint_quad(quad(Bounds { origin, size: sz }, px(thick / 2.), color, px(0.), gpui::transparent_black(), Default::default()));

        // Press: grab the thumb, or page towards the click on the track.
        {
            let (state, handle, hitbox) = (state.clone(), handle.clone(), hitbox.clone());
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left || !hitbox.is_hovered(window) {
                    return;
                }
                let (max, scrolled) = current(&handle, axis);
                let Some(g) = geometry(track_len, max, scrolled) else { return };
                let pos = along(axis, ev.position) - track_origin;
                if pos >= g.thumb_start && pos <= g.thumb_start + g.thumb_len {
                    state.grab.set(Some(pos - g.thumb_start));
                } else {
                    let page = (g.track - 24.0).max(24.0);
                    let to = if pos < g.thumb_start { scrolled - page } else { scrolled + page };
                    set_scrolled(&handle, axis, to.clamp(0.0, g.max));
                }
                cx.stop_propagation();
                window.refresh();
            });
        }
        // Drag the thumb; also repaint when the hover state changes.
        {
            let (state, handle, hitbox) = (state.clone(), handle.clone(), hitbox.clone());
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if let Some(grab) = state.grab.get() {
                    if !ev.dragging() {
                        state.grab.set(None);
                        window.refresh();
                        return;
                    }
                    let (max, scrolled) = current(&handle, axis);
                    if let Some(g) = geometry(track_len, max, scrolled) {
                        let travel = (g.track - g.thumb_len).max(1.0);
                        let start = (along(axis, ev.position) - track_origin - grab).clamp(0.0, travel);
                        set_scrolled(&handle, axis, start / travel * g.max);
                    }
                    window.refresh();
                } else {
                    let h = hitbox.is_hovered(window);
                    if h != state.hovered.get() {
                        state.hovered.set(h);
                        window.refresh();
                    }
                }
            });
        }
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble && state.grab.take().is_some() {
                window.refresh();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::geometry;

    #[test]
    fn thumb_geometry() {
        assert!(geometry(100.0, 0.0, 0.0).is_none(), "nothing to scroll");
        let top = geometry(100.0, 300.0, 0.0).unwrap();
        assert_eq!(top.thumb_start, 0.0);
        assert_eq!(top.thumb_len, 28.0f32.max(100.0 * 100.0 / 400.0));
        let bottom = geometry(100.0, 300.0, 300.0).unwrap();
        assert!((bottom.thumb_start + bottom.thumb_len - 100.0).abs() < 0.01, "thumb ends at the track end");
        // Huge content keeps a grabbable thumb.
        assert_eq!(geometry(100.0, 1_000_000.0, 0.0).unwrap().thumb_len, 28.0);
    }
}

/// Wrap a scrollable child (which should flex to fill) with a vertical scrollbar.
pub fn with_vertical(id: &'static str, content: impl gpui::IntoElement, handle: ScrollHandle) -> gpui::Div {
    use gpui::{ParentElement, Styled, div};
    div().relative().flex().flex_col().flex_1().min_h_0().min_w_0().child(content).child(Scrollbar::vertical(id, handle))
}
