//! Commit graph lane layout.
//!
//! Each row stores only the line segments that cross it, split into an upper
//! half (row top → node centre line) and a lower half (centre → row bottom).
//! A segment is 5 bytes, so even 100k commits with a dozen lanes stay small.

use std::collections::HashMap;

/// A line segment inside one row. `from`/`to` are lane indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: u16,
    pub to: u16,
    pub color: u8,
}

#[derive(Clone, Debug, Default)]
pub struct GraphRow {
    pub lane: u16,
    pub color: u8,
    /// Segments from the top edge of the row to its centre line.
    pub upper: Box<[Edge]>,
    /// Segments from the centre line to the bottom edge of the row.
    pub lower: Box<[Edge]>,
}

impl GraphRow {
    /// Number of lanes this row touches (for sizing the graph column).
    pub fn width(&self) -> u16 {
        let m = self
            .upper
            .iter()
            .chain(self.lower.iter())
            .map(|e| e.from.max(e.to))
            .max()
            .unwrap_or(0);
        m.max(self.lane) + 1
    }
}

pub const PALETTE_LEN: u8 = 8;

/// Rows between stored layout snapshots. Rendering row `i` replays at most
/// this many steps, so memory is O(rows / CHECKPOINT × lanes) instead of
/// O(rows × lanes) (git.git: ~21M edges → a few hundred KB).
pub const CHECKPOINT: usize = 512;

/// The lane state machine. `step` turns one commit into one row.
#[derive(Clone, Debug, Default)]
pub struct LaneState {
    /// lanes[k] = Some(row index this lane is waiting for)
    lanes: Vec<Option<u32>>,
    lane_color: Vec<u8>,
    next_color: u8,
}

impl LaneState {
    fn alloc_color(&mut self) -> u8 {
        let c = self.next_color;
        self.next_color = (self.next_color + 1) % PALETTE_LEN;
        c
    }

    fn free_lane(&mut self) -> usize {
        self.lanes.iter().position(Option::is_none).unwrap_or_else(|| {
            self.lanes.push(None);
            self.lane_color.push(0);
            self.lanes.len() - 1
        })
    }

    /// Advance past commit `i` whose parents are `ps`; returns its row when `emit`.
    ///
    /// A `side` row (a stash) never continues its parent's lane: it sits in a
    /// lane of its own on the right and joins its parent diagonally, so it reads
    /// as a short branch off the commit it was made on.
    pub fn step(&mut self, i: u32, ps: &[u32], emit: bool, side: bool) -> Option<GraphRow> {
        // Lanes that were waiting for this commit.
        let mut incoming: Vec<usize> = Vec::new();
        for (k, l) in self.lanes.iter().enumerate() {
            if *l == Some(i) {
                incoming.push(k);
            }
        }

        // For a side row, decide the parent's lane first (the lane already
        // waiting for it, or the first free one) and put the node to its right.
        let mut side_parent_lane = None;
        let node = match incoming.first() {
            Some(&k) => k,
            None if side => {
                let p0 = ps.first().copied().filter(|&p| p != u32::MAX);
                let planned = p0
                    .and_then(|p| self.lanes.iter().position(|l| *l == Some(p)))
                    .unwrap_or_else(|| self.lanes.iter().position(Option::is_none).unwrap_or(self.lanes.len()));
                side_parent_lane = p0.map(|_| planned);
                let k = self.lanes.len().max(planned + 1);
                while self.lanes.len() <= k {
                    self.lanes.push(None);
                    self.lane_color.push(0);
                }
                self.lane_color[k] = self.alloc_color();
                k
            }
            None => {
                // Branch tip: take first free lane.
                let k = self.free_lane();
                self.lane_color[k] = self.alloc_color();
                k
            }
        };
        let node_color = self.lane_color[node];

        let mut upper = Vec::new();
        if emit {
            for (k, l) in self.lanes.iter().enumerate() {
                if let Some(target) = l {
                    let to = if *target == i { node } else { k };
                    upper.push(Edge { from: k as u16, to: to as u16, color: self.lane_color[k] });
                }
            }
        }

        // This commit is consumed; free its lanes.
        for &k in &incoming {
            self.lanes[k] = None;
        }

        // Assign parents.
        let mut from_node: Vec<usize> = Vec::new();
        for (pi, &p) in ps.iter().enumerate() {
            if p == u32::MAX {
                continue;
            }
            if let (0, Some(k)) = (pi, side_parent_lane) {
                if self.lanes[k] != Some(p) {
                    self.lanes[k] = Some(p);
                    self.lane_color[k] = self.alloc_color();
                }
                from_node.push(k);
            } else if pi == 0 && !side {
                self.lanes[node] = Some(p);
                self.lane_color[node] = node_color;
                from_node.push(node);
            } else if let Some(k) = self.lanes.iter().position(|l| *l == Some(p)) {
                from_node.push(k);
            } else {
                let k = self.free_lane();
                self.lanes[k] = Some(p);
                self.lane_color[k] = self.alloc_color();
                from_node.push(k);
            }
        }

        let row = emit.then(|| {
            let mut lower = Vec::new();
            for e in upper.iter().filter(|e| e.from == e.to && !incoming.contains(&(e.from as usize))) {
                // Lanes passing beside the node continue downwards.
                lower.push(*e);
            }
            for &k in &from_node {
                // A side row (stash) joins its parent in its own colour.
                let color = if side && Some(k) == side_parent_lane { node_color } else { self.lane_color[k] };
                lower.push(Edge { from: node as u16, to: k as u16, color });
            }
            GraphRow {
                lane: node as u16,
                color: node_color,
                upper: upper.into_boxed_slice(),
                lower: lower.into_boxed_slice(),
            }
        });

        while self.lanes.last() == Some(&None) {
            self.lanes.pop();
            self.lane_color.pop();
        }
        row
    }

    fn width(&self) -> u16 {
        self.lanes.len() as u16
    }
}

/// Lazily materialised graph: only snapshots are kept; rows are rebuilt on demand.
pub struct Graph {
    checkpoints: Vec<LaneState>,
    /// Bit per row: side rows (stashes), see [`LaneState::step`].
    side: Vec<u64>,
    pub max_lanes: u16,
}

fn bit(bits: &[u64], i: usize) -> bool {
    bits.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
}

impl Graph {
    pub fn build(parents: &[Box<[u32]>]) -> Self {
        Self::build_with_side(parents, &[])
    }

    /// `side_rows` lists rows drawn as side branches (stashes).
    pub fn build_with_side(parents: &[Box<[u32]>], side_rows: &[u32]) -> Self {
        let mut side = vec![0u64; parents.len().div_ceil(64)];
        for &r in side_rows {
            if let Some(w) = side.get_mut(r as usize / 64) {
                *w |= 1 << (r % 64);
            }
        }
        let mut state = LaneState::default();
        let mut checkpoints = Vec::with_capacity(parents.len() / CHECKPOINT + 1);
        let mut max_lanes = 1u16;
        for (i, ps) in parents.iter().enumerate() {
            if i % CHECKPOINT == 0 {
                let mut snap = state.clone();
                snap.lanes.shrink_to_fit();
                snap.lane_color.shrink_to_fit();
                checkpoints.push(snap);
            }
            // Width before the step covers the upper half; after covers the lower half.
            max_lanes = max_lanes.max(state.width());
            state.step(i as u32, ps, false, bit(&side, i));
            max_lanes = max_lanes.max(state.width());
        }
        Self { checkpoints, side, max_lanes }
    }

    /// Rows for `range`, recomputed from the nearest snapshot.
    pub fn rows(&self, parents: &[Box<[u32]>], range: std::ops::Range<usize>) -> Vec<GraphRow> {
        let end = range.end.min(parents.len());
        if range.start >= end {
            return Vec::new();
        }
        let cp = range.start / CHECKPOINT;
        let mut state = self.checkpoints[cp].clone();
        let mut out = Vec::with_capacity(end - range.start);
        for i in cp * CHECKPOINT..end {
            if let Some(row) = state.step(i as u32, &parents[i], i >= range.start, bit(&self.side, i)) {
                out.push(row);
            }
        }
        out
    }
}

/// Eagerly compute every row (tests and small histories).
pub fn layout(parents: &[Box<[u32]>]) -> Vec<GraphRow> {
    let mut state = LaneState::default();
    parents.iter().enumerate().map(|(i, ps)| state.step(i as u32, ps, true, false).unwrap()).collect()
}

/// Map ids to row indices and turn parent ids into indices.
pub fn index_parents<K: std::hash::Hash + Eq + Copy>(
    ids: &[K],
    parent_ids: &[Vec<K>],
) -> Vec<Box<[u32]>> {
    let pos: HashMap<K, u32> = ids.iter().enumerate().map(|(i, id)| (*id, i as u32)).collect();
    parent_ids
        .iter()
        .map(|ps| ps.iter().map(|p| *pos.get(p).unwrap_or(&u32::MAX)).collect())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&[u32]]) -> Vec<Box<[u32]>> {
        v.iter().map(|x| x.to_vec().into_boxed_slice()).collect()
    }

    #[test]
    fn linear() {
        let rows = layout(&p(&[&[1], &[2], &[]]));
        assert!(rows.iter().all(|r| r.lane == 0));
        assert_eq!(&*rows[1].upper, &[Edge { from: 0, to: 0, color: 0 }]);
        assert!(rows[2].lower.is_empty());
    }

    #[test]
    fn merge_and_fork() {
        // 0 = merge(1, 2); 1 -> 3; 2 -> 3; 3 root
        let rows = layout(&p(&[&[1, 2], &[3], &[3], &[]]));
        assert_eq!(rows[0].lane, 0);
        assert_eq!(rows[0].lower.len(), 2);
        assert_eq!(rows[1].lane, 0);
        assert_eq!(rows[2].lane, 1);
        // Row 1: lane 1 passes through.
        assert!(rows[1].lower.iter().any(|e| e.from == 1 && e.to == 1));
        // Row 3: both lanes converge on lane 0.
        assert_eq!(rows[3].lane, 0);
        assert!(rows[3].upper.iter().any(|e| e.from == 1 && e.to == 0));
    }

    #[test]
    fn lazy_matches_eager() {
        // A long history with periodic merges and side branches.
        let n = (CHECKPOINT * 3 + 17) as u32;
        let parents: Vec<Box<[u32]>> = (0..n)
            .map(|i| {
                let mut v = Vec::new();
                if i + 1 < n {
                    v.push(i + 1);
                }
                if i % 7 == 0 && i + 5 < n {
                    v.push(i + 5);
                }
                v.into_boxed_slice()
            })
            .collect();
        let eager = layout(&parents);
        let g = Graph::build(&parents);
        for start in [0usize, 3, CHECKPOINT - 1, CHECKPOINT, CHECKPOINT * 2 + 100] {
            let lazy = g.rows(&parents, start..start + 40);
            for (k, row) in lazy.iter().enumerate() {
                let e = &eager[start + k];
                assert_eq!((row.lane, &row.upper, &row.lower), (e.lane, &e.upper, &e.lower));
            }
        }
    }

    #[test]
    fn side_row_branches_off() {
        // 0 = stash on 1; 1 -> 2.
        let p: Vec<Box<[u32]>> = vec![Box::new([1]), Box::new([2]), Box::new([])];
        let g = Graph::build_with_side(&p, &[0]);
        let rows = g.rows(&p, 0..3);
        assert_ne!(rows[0].lane, rows[1].lane, "stash has its own lane");
        // The stash's edge goes diagonally into its base's lane.
        assert!(rows[0].lower.iter().any(|e| e.from == rows[0].lane && e.to == rows[1].lane));
        assert_eq!(rows[1].lane, rows[2].lane, "the branch continues straight");
        assert!(rows[0].lane > rows[1].lane, "stash sits to the right of its branch");
        assert_eq!(rows[1].lane, 0);
    }

    #[test]
    fn two_tips() {
        // 0 -> 2, 1 -> 2
        let rows = layout(&p(&[&[2], &[2], &[]]));
        assert_eq!(rows[1].lane, 1);
        assert!(rows[1].upper.iter().any(|e| e.from == 0 && e.to == 0));
        assert!(rows[2].upper.iter().any(|e| e.from == 1 && e.to == 0));
    }
}
