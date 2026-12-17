//! Paints one row of the commit graph.
//!
//! A lane change is drawn as one S-curve spanning a whole row, from a commit's
//! centre line to the next row's centre line, so branches bend the way a tree's
//! limbs do. The layout splits every row at its centre (upper/lower halves), so
//! each row paints its half of the curve; it needs the neighbouring halves
//! (`prev_lower`, `next_upper`) to know where a curve continues.

use gpui::{BorderStyle, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point, Styled, canvas, point, px, quad, size};
use gitnamoo_core::graph::{Edge, GraphRow};

use crate::theme;

pub const LANE_W: f32 = 16.0;
pub const MAX_DRAWN_LANES: u16 = 12;
const PAD: f32 = 10.0;
const BRANCH_W: f32 = 2.4;
const TRUNK_W: f32 = 3.0;
const DOT_R: f32 = 4.5;
const RING_W: f32 = 1.5;

pub fn width_for(lanes: u16) -> Pixels {
    px(PAD * 2.0 + LANE_W * lanes.clamp(1, MAX_DRAWN_LANES) as f32)
}

/// Lanes that fit in a graph column of `width`.
pub fn lanes_for(width: f32) -> u16 {
    (((width - PAD * 2.0) / LANE_W).floor().max(1.0)) as u16
}

pub struct Cell {
    pub row: GraphRow,
    /// The row above's lower half, if there is a row above.
    pub prev_lower: Option<Box<[Edge]>>,
    /// The row below's upper half, if there is a row below.
    pub next_upper: Option<Box<[Edge]>>,
    /// The row above's commit: (lane, colour index).
    pub prev_node: Option<(u16, u8)>,
    /// (colour index, lane) of the checked-out branch's first-parent line, drawn
    /// as the ink trunk. `None` above the HEAD row.
    pub trunk: Option<(u8, u16)>,
    pub is_head: bool,
    /// The row's background, used to ring the dot so lines pass behind it.
    pub ring: Hsla,
}

/// Across the boundary into `lane`, does one edge come in and one go out with
/// exactly one lane change between them? Then the two halves are one S-curve
/// from lane `.0` to lane `.1`.
fn joined(lower: &[Edge], upper: &[Edge], lane: u16) -> Option<(u16, u16)> {
    let mut ins = lower.iter().filter(|e| e.to == lane);
    let mut outs = upper.iter().filter(|e| e.from == lane);
    let (i, o) = (ins.next()?, outs.next()?);
    if ins.next().is_some() || outs.next().is_some() {
        return None;
    }
    match (i.from != lane, o.to != lane) {
        (true, false) => Some((i.from, lane)),
        (false, true) => Some((lane, o.to)),
        _ => None,
    }
}

pub fn graph_cell(cell: Cell, width: f32) -> impl IntoElement {
    let max_lanes = lanes_for(width);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let Cell { row, prev_lower, next_upper, prev_node, trunk, is_head, ring } = &cell;
            let x = |lane: u16| bounds.origin.x + px(PAD + LANE_W * lane as f32 + LANE_W / 2.0);
            let top = bounds.origin.y;
            let h = bounds.size.height;
            let mid = top + h / 2.0;
            let bot = top + h;
            let fits = |a: u16, b: u16| a < max_lanes && b < max_lanes;
            // Only straight runs on the trunk's lane are ink; a branch joining or
            // leaving the trunk keeps the branch's colour and weight.
            let on_trunk = |c: u8, a: u16, b: u16| trunk.is_some_and(|(tc, tl)| tc == c && a == tl && b == tl);
            let style = |trunk: bool, c: u8| -> (Hsla, f32) {
                if trunk { (theme::trunk(), TRUNK_W) } else { (theme::lane(c), BRANCH_W) }
            };

            // Collect paths, then paint branches before the trunk so the trunk sits on top.
            let mut paths: Vec<(bool, Hsla, f32, Vec<Point<Pixels>>)> = Vec::new();
            let mut add = |c: u8, straight_on: Option<u16>, pts: Vec<Point<Pixels>>| {
                let t = straight_on.is_some_and(|l| on_trunk(c, l, l));
                let (color, w) = style(t, c);
                paths.push((t, color, w, pts));
            };

            // A lane change across a whole row, from (x0, y0) to (x1, y0 + h), cut
            // at the row boundary y0 + h/2. Near lanes: an S with vertical ends.
            // Far lanes: an elbow, a quarter turn of radius h/2 into a level run
            // and a quarter turn out, so long joins don't become slanted bars.
            // Each half is a list of cubic segments: [start, c1, c2, end, c1, c2, end, …].
            const K: f32 = 0.5523; // cubic approximation of a quarter circle
            let r = h / 2.0;
            let far = |x0: Pixels, x1: Pixels| (x1 - x0).abs() > r * 2.0;
            let first_half = |x0: Pixels, x1: Pixels, y0: Pixels| {
                let xm = (x0 + x1) / 2.0;
                if far(x0, x1) {
                    let dir = if x1 > x0 { 1.0 } else { -1.0 };
                    let xc = x0 + r * dir;
                    vec![
                        point(x0, y0),
                        point(x0, y0 + r * K),
                        point(xc - r * (K * dir), y0 + r),
                        point(xc, y0 + r),
                        point(xc, y0 + r),
                        point(xm, y0 + r),
                        point(xm, y0 + r),
                    ]
                } else {
                    vec![
                        point(x0, y0),
                        point(x0, y0 + h / 4.0),
                        point((x0 * 3.0 + x1) / 4.0, y0 + h * 3.0 / 8.0),
                        point(xm, y0 + r),
                    ]
                }
            };
            let second_half = |x0: Pixels, x1: Pixels, y0: Pixels| {
                let xm = (x0 + x1) / 2.0;
                if far(x0, x1) {
                    let dir = if x1 > x0 { 1.0 } else { -1.0 };
                    let xc = x1 - r * dir;
                    vec![
                        point(xm, y0 + r),
                        point(xm, y0 + r),
                        point(xc, y0 + r),
                        point(xc, y0 + r),
                        point(xc + r * (K * dir), y0 + r),
                        point(x1, y0 + h - r * K),
                        point(x1, y0 + h),
                    ]
                } else {
                    vec![
                        point(xm, y0 + r),
                        point((x0 + x1 * 3.0) / 4.0, y0 + h * 5.0 / 8.0),
                        point(x1, y0 + h * 3.0 / 4.0),
                        point(x1, y0 + h),
                    ]
                }
            };
            // A lane change squeezed into half a row (no neighbour to share with):
            // an S for a near lane, else an elbow with corners of a quarter row.
            let half_row = |x0: Pixels, x1: Pixels, y0: Pixels, y1: Pixels| {
                let q = (y1 - y0) / 2.0;
                if (x1 - x0).abs() > q * 2.0 {
                    let dir = if x1 > x0 { 1.0 } else { -1.0 };
                    let (a, b) = (x0 + q * dir, x1 - q * dir);
                    vec![
                        point(x0, y0),
                        point(x0, y0 + q * K),
                        point(a - q * (K * dir), y0 + q),
                        point(a, y0 + q),
                        point(a, y0 + q),
                        point(b, y0 + q),
                        point(b, y0 + q),
                        point(b + q * (K * dir), y0 + q),
                        point(x1, y1 - q * K),
                        point(x1, y1),
                    ]
                } else {
                    let my = (y0 + y1) / 2.0;
                    vec![point(x0, y0), point(x0, my), point(x1, my), point(x1, y1)]
                }
            };

            let trunk_lane = trunk.map(|(_, l)| l);
            // The trunk starts at the HEAD row: the row above had none.
            let prev_trunk_lane = if *is_head { None } else { trunk_lane };
            for e in row.upper.iter().filter(|e| fits(e.from, e.to)) {
                let pair = prev_lower.as_deref().and_then(|l| joined(l, &row.upper, e.from));
                match pair {
                    Some((a, b)) if fits(a, b) && b == e.to && a != b => {
                        // The other half of this curve was painted by the row above: use the
                        // same colour it chose (see the lower loop), so the curve never
                        // changes colour where it crosses the row boundary.
                        let c = prev_lower
                            .as_deref()
                            .and_then(|l| l.iter().find(|i| i.from == a && i.to == b))
                            .map_or(e.color, |i| match prev_node {
                                Some((lane, pc)) if *lane == a && Some(b) == prev_trunk_lane => *pc,
                                _ => i.color,
                            });
                        add(c, None, second_half(x(a), x(b), mid - h));
                    }
                    _ if e.from == e.to => add(e.color, Some(e.from), vec![point(x(e.from), top), point(x(e.to), mid)]),
                    _ => add(e.color, None, half_row(x(e.from), x(e.to), top, mid)),
                }
            }
            for e in row.lower.iter().filter(|e| fits(e.from, e.to)) {
                let pair = next_upper.as_deref().and_then(|u| joined(&row.lower, u, e.to));
                // This commit stepping onto the trunk: keep its own colour.
                let c = if e.from != e.to && e.from == row.lane && Some(e.to) == trunk_lane { row.color } else { e.color };
                match pair {
                    Some((a, b)) if fits(a, b) && a == e.from && a != b => add(c, None, first_half(x(a), x(b), mid)),
                    _ if e.from == e.to => add(c, Some(e.from), vec![point(x(e.from), mid), point(x(e.to), bot)]),
                    _ => add(c, None, half_row(x(e.from), x(e.to), mid, bot)),
                }
            }

            paths.sort_by_key(|p| p.0);
            for (_, color, w, pts) in paths {
                let mut b = PathBuilder::stroke(px(w));
                b.move_to(pts[0]);
                if pts.len() == 2 {
                    b.line_to(pts[1]);
                } else {
                    for c in pts[1..].chunks_exact(3) {
                        b.cubic_bezier_to(c[2], c[0], c[1]);
                    }
                }
                if let Ok(path) = b.build() {
                    window.paint_path(path, color);
                }
            }

            if row.lane < max_lanes {
                let c = x(row.lane);
                let (color, _) = style(on_trunk(row.color, row.lane, row.lane), row.color);
                // HEAD: hollow, a thick ring of the line's colour. Others: a filled
                // dot inside a ring of the row's background.
                let (r, fill, border, bw) = if *is_head {
                    (DOT_R + 2.0, *ring, color, TRUNK_W)
                } else {
                    (DOT_R + RING_W, color, *ring, RING_W)
                };
                window.paint_quad(quad(
                    Bounds { origin: point(c - px(r), mid - px(r)), size: size(px(2.0 * r), px(2.0 * r)) },
                    px(r),
                    fill,
                    px(bw),
                    border,
                    BorderStyle::default(),
                ));
            }
        },
    )
    .w(px(width))
    .h_full()
    .flex_shrink_0()
}
