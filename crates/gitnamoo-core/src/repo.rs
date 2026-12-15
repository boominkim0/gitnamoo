//! Read-side repository access through gitoxide.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gix::ObjectId;
use gix::revision::walk::Sorting;

use crate::graph::{self, Graph, GraphRow};
use crate::lru::Lru;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RefKind {
    Head,
    Local,
    Remote,
    Tag,
    /// A stash entry (`stash@{n}`), drawn branching off the commit it was made on.
    Stash,
}

#[derive(Clone, Debug)]
pub struct RefLabel {
    pub kind: RefKind,
    /// Short name, e.g. `main`, `origin/main`, `v1.0`.
    pub name: Box<str>,
    pub target: ObjectId,
}

/// Minimal per-commit data kept for the entire history.
/// Text (summary, author) is loaded lazily for visible rows only.
pub struct History {
    pub ids: Vec<ObjectId>,
    pub parents: Vec<Box<[u32]>>,
    pub graph: Graph,
    pub max_lanes: u16,
    /// Row index → labels to draw next to the summary.
    pub labels: HashMap<u32, Vec<RefLabel>>,
    pub head_row: Option<u32>,
    /// Bit per row: reachable from HEAD (i.e. part of the checked-out branch).
    on_head: Vec<u64>,
}

impl History {
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    /// Graph rows for the visible range only.
    pub fn graph_rows(&self, range: std::ops::Range<usize>) -> Vec<GraphRow> {
        self.graph.rows(&self.parents, range)
    }

    pub fn is_stash(&self, row: usize) -> bool {
        self.labels.get(&(row as u32)).is_some_and(|l| l.iter().any(|r| r.kind == RefKind::Stash))
    }

    pub fn is_on_head(&self, row: usize) -> bool {
        self.on_head.get(row / 64).is_some_and(|w| w >> (row % 64) & 1 == 1)
    }

    pub fn row_of(&self, id: &ObjectId) -> Option<u32> {
        self.ids.iter().position(|x| x == id).map(|i| i as u32)
    }
}

#[derive(Clone, Debug)]
pub struct CommitSummary {
    pub summary: Box<str>,
    pub author: Box<str>,
    pub author_email: Box<str>,
    pub time: i64,
    pub offset: i32,
}

#[derive(Clone, Debug)]
pub struct CommitDetail {
    pub id: ObjectId,
    pub parents: Vec<ObjectId>,
    pub author: String,
    pub author_email: String,
    pub author_time: (i64, i32),
    pub committer: String,
    pub committer_time: (i64, i32),
    pub message: String,
}

/// Rows reachable from `start` by following parents, as a bitset.
fn reachable(parents: &[Box<[u32]>], start: Option<u32>) -> Vec<u64> {
    let mut bits = vec![0u64; parents.len().div_ceil(64)];
    let mut stack: Vec<u32> = start.into_iter().collect();
    while let Some(r) = stack.pop() {
        let (w, b) = (r as usize / 64, r as usize % 64);
        if bits[w] >> b & 1 == 1 {
            continue;
        }
        bits[w] |= 1 << b;
        stack.extend(parents[r as usize].iter().copied().filter(|&p| p != u32::MAX));
    }
    bits
}

#[cfg(test)]
mod tests {
    #[test]
    fn reachable_from_head() {
        // 0 -> 2, 1 -> 2, 2 -> 3; HEAD = 1, so row 0 is on another branch.
        let p: Vec<Box<[u32]>> = vec![Box::new([2]), Box::new([2]), Box::new([3]), Box::new([])];
        let bits = super::reachable(&p, Some(1));
        let on = |r: usize| bits[r / 64] >> (r % 64) & 1 == 1;
        assert!(!on(0) && on(1) && on(2) && on(3));
        assert!(super::reachable(&p, None).iter().all(|w| *w == 0));
    }
}

pub struct Repo {
    repo: gix::Repository,
    workdir: PathBuf,
    summaries: Lru<ObjectId, CommitSummary>,
}

impl Repo {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut repo = gix::discover(path.as_ref())
            .with_context(|| format!("Git 저장소를 찾을 수 없습니다: {}", path.as_ref().display()))?;
        // Small object cache: enough for scrolling, bounded memory.
        repo.object_cache_size(Some(4 * 1024 * 1024));
        let workdir = repo
            .workdir()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| repo.git_dir().to_path_buf());
        Ok(Self { repo, workdir, summaries: Lru::new(NonZeroUsize::new(512).unwrap()) })
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn name(&self) -> String {
        self.workdir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workdir.display().to_string())
    }

    pub fn head_branch(&self) -> Option<String> {
        self.repo
            .head_name()
            .ok()
            .flatten()
            .map(|n| n.shorten().to_string())
    }

    pub fn refs(&self) -> Result<Vec<RefLabel>> {
        let mut out = Vec::new();
        let platform = self.repo.references()?;
        for r in platform.all()? {
            let Ok(mut r) = r else { continue };
            let full = r.name().as_bstr().to_string();
            let (kind, short) = if let Some(s) = full.strip_prefix("refs/heads/") {
                (RefKind::Local, s)
            } else if let Some(s) = full.strip_prefix("refs/remotes/") {
                if s.ends_with("/HEAD") {
                    continue;
                }
                (RefKind::Remote, s)
            } else if let Some(s) = full.strip_prefix("refs/tags/") {
                (RefKind::Tag, s)
            } else {
                continue;
            };
            let short: Box<str> = short.into();
            let Ok(id) = r.peel_to_id() else { continue };
            out.push(RefLabel { kind, name: short, target: id.detach() });
        }
        if self.head_branch().is_none() {
            if let Ok(id) = self.repo.head_id() {
                out.push(RefLabel { kind: RefKind::Head, name: "HEAD".into(), target: id.detach() });
            }
        }
        out.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// Walk every ref in `git log --all --date-order` order and lay out the graph.
    /// `stashes` are `(stash commit, "stash@{n}")`; each becomes a row whose only
    /// parent is the commit the stash was made on (its index/untracked helper
    /// commits are not shown).
    pub fn load_history(&self, refs: &[RefLabel], stashes: &[(ObjectId, String)]) -> Result<History> {
        let mut tips: Vec<ObjectId> = refs.iter().map(|r| r.target).collect();
        if let Ok(h) = self.repo.head_id() {
            tips.push(h.detach());
        }
        tips.sort();
        tips.dedup();
        // Tags may point at non-commits (e.g. trees); keep commits only.
        tips.retain(|id| self.repo.find_commit(*id).is_ok());

        let mut ids = Vec::new();
        let mut parent_ids = Vec::new();
        let mut times = Vec::new();
        if !tips.is_empty() {
            let walk = self.repo.rev_walk(tips).sorting(Sorting::DateOrder).all()?;
            for info in walk {
                let info = info?;
                ids.push(info.id);
                times.push(info.commit_time.unwrap_or(0));
                parent_ids.push(info.parent_ids.iter().copied().collect::<Vec<_>>());
            }
        }
        let stash_labels = self.insert_stashes(stashes, &mut ids, &mut parent_ids, &times);
        let stash_rows: std::collections::HashSet<ObjectId> = stash_labels.iter().map(|l| l.target).collect();
        drop(times);
        let parents = graph::index_parents(&ids, &parent_ids);
        drop(parent_ids);
        let side: Vec<u32> = (0..ids.len() as u32).filter(|r| stash_rows.contains(&ids[*r as usize])).collect();
        let graph = Graph::build_with_side(&parents, &side);
        let max_lanes = graph.max_lanes;

        let pos: HashMap<ObjectId, u32> =
            ids.iter().enumerate().map(|(i, id)| (*id, i as u32)).collect();
        let mut labels: HashMap<u32, Vec<RefLabel>> = HashMap::new();
        for r in refs.iter().chain(stash_labels.iter()) {
            if let Some(&row) = pos.get(&r.target) {
                labels.entry(row).or_default().push(r.clone());
            }
        }
        let head_row = self.repo.head_id().ok().and_then(|h| pos.get(&h.detach()).copied());

        let on_head = reachable(&parents, head_row);
        Ok(History { ids, parents, graph, max_lanes, labels, head_row, on_head })
    }

    /// Splice stash rows into the walk: each goes in date order, but always
    /// above (newer than) the commit it was made on.
    fn insert_stashes(
        &self,
        stashes: &[(ObjectId, String)],
        ids: &mut Vec<ObjectId>,
        parent_ids: &mut Vec<Vec<ObjectId>>,
        times: &[i64],
    ) -> Vec<RefLabel> {
        let pos: HashMap<ObjectId, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        // (insert before row, stash time, id, base, name)
        let mut inserts = Vec::new();
        for (id, name) in stashes {
            let Ok(commit) = self.repo.find_commit(*id) else { continue };
            let Some(base) = commit.parent_ids().next().map(|p| p.detach()) else { continue };
            let time = commit.time().map(|t| t.seconds).unwrap_or(0);
            let by_time = times.iter().position(|&t| t <= time).unwrap_or(times.len());
            let at = pos.get(&base).map_or(by_time, |&b| by_time.min(b));
            inserts.push((at, time, *id, base, name.clone()));
        }
        if inserts.is_empty() {
            return Vec::new();
        }
        inserts.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut new_ids = Vec::with_capacity(ids.len() + inserts.len());
        let mut new_parents = Vec::with_capacity(ids.len() + inserts.len());
        let mut labels = Vec::new();
        let mut next = inserts.into_iter().peekable();
        let old_ids = std::mem::take(ids);
        let old_parents = std::mem::take(parent_ids);
        for (i, (id, ps)) in old_ids.into_iter().zip(old_parents).enumerate() {
            while let Some((_, _, sid, base, name)) = next.next_if(|s| s.0 == i) {
                new_ids.push(sid);
                new_parents.push(vec![base]);
                labels.push(RefLabel { kind: RefKind::Stash, name: name.into(), target: sid });
            }
            new_ids.push(id);
            new_parents.push(ps);
        }
        for (_, _, sid, base, name) in next {
            new_ids.push(sid);
            new_parents.push(vec![base]);
            labels.push(RefLabel { kind: RefKind::Stash, name: name.into(), target: sid });
        }
        *ids = new_ids;
        *parent_ids = new_parents;
        labels
    }

    /// Summary line for a visible row (cached, bounded).
    pub fn summary(&mut self, id: ObjectId) -> Option<CommitSummary> {
        if let Some(s) = self.summaries.get(&id) {
            return Some(s.clone());
        }
        let commit = self.repo.find_commit(id).ok()?;
        let author = commit.author().ok()?;
        let time = author.time().ok()?;
        let msg = commit.message_raw_sloppy().to_string();
        let summary = msg.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().into();
        let s = CommitSummary {
            summary,
            author: author.name.to_string().into(),
            author_email: author.email.to_string().into(),
            time: time.seconds,
            offset: time.offset,
        };
        self.summaries.put(id, s.clone());
        Some(s)
    }

    pub fn detail(&self, id: ObjectId) -> Result<CommitDetail> {
        let commit = self.repo.find_commit(id)?;
        let author = commit.author()?;
        let committer = commit.committer()?;
        let at = author.time()?;
        let ct = committer.time()?;
        Ok(CommitDetail {
            id,
            parents: commit.parent_ids().map(|p| p.detach()).collect(),
            author: author.name.to_string(),
            author_email: author.email.to_string(),
            author_time: (at.seconds, at.offset),
            committer: committer.name.to_string(),
            committer_time: (ct.seconds, ct.offset),
            message: commit.message_raw_sloppy().to_string().trim_end().to_string(),
        })
    }
}
