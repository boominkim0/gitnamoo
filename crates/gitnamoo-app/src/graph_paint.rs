//! Paints one row of the commit graph.

use gpui::{
    BorderStyle, Bounds, IntoElement, PathBuilder, Pixels, Styled, canvas, point, px, quad, size,
    white,
};
use gitnamoo_core::graph::GraphRow;

use crate::theme;

pub const LANE_W: f32 = 14.0;
pub const MAX_DRAWN_LANES: u16 = 12;
const PAD: f32 = 6.0;

pub fn width_for(lanes: u16) -> Pixels {
    px(PAD * 2.0 + LANE_W * lanes.clamp(1, MAX_DRAWN_LANES) as f32)
}

/// Lanes that fit in a graph column of `width`.
pub fn lanes_for(width: f32) -> u16 {
    (((width - PAD * 2.0) / LANE_W).floor().max(1.0)) as u16
}

pub fn graph_cell(row: GraphRow, width: f32, is_head: bool) -> impl IntoElement {
    let max_lanes = lanes_for(width);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let x = |lane: u16| bounds.origin.x + px(PAD + LANE_W * lane as f32 + LANE_W / 2.0);
            let top = bounds.origin.y;
            let h = bounds.size.height;
            let mid = top + h / 2.0;
            let bot = top + h;
            let visible = |e: &gitnamoo_core::graph::Edge| e.from < max_lanes && e.to < max_lanes;

            let mut seg = |x0: Pixels, y0: Pixels, x1: Pixels, y1: Pixels, color| {
                let mut b = PathBuilder::stroke(px(1.6));
                b.move_to(point(x0, y0));
                if x0 == x1 {
                    b.line_to(point(x1, y1));
                } else {
                    let my = (y0 + y1) / 2.0;
                    b.cubic_bezier_to(point(x1, y1), point(x0, my), point(x1, my));
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, theme::lane(color));
                }
            };
            for e in row.upper.iter().filter(|e| visible(e)) {
                seg(x(e.from), top, x(e.to), mid, e.color);
            }
            for e in row.lower.iter().filter(|e| visible(e)) {
                seg(x(e.from), mid, x(e.to), bot, e.color);
            }
            if row.lane < max_lanes {
                let r = if is_head { 5.0 } else { 4.0 };
                let c = x(row.lane);
                let fill = if is_head { white().into() } else { theme::lane(row.color) };
                window.paint_quad(quad(
                    Bounds { origin: point(c - px(r), mid - px(r)), size: size(px(2.0 * r), px(2.0 * r)) },
                    px(r),
                    fill,
                    px(if is_head { 2.0 } else { 1.0 }),
                    if is_head { theme::lane(row.color) } else { white().into() },
                    BorderStyle::default(),
                ));
            }
        },
    )
    .w(px(width))
    .h_full()
    .flex_shrink_0()
}
