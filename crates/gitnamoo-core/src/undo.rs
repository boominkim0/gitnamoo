//! Undoing the last history-changing operation, and the HEAD reflog.
//!
//! Before an operation the app records where HEAD (and its branch) pointed;
//! undo moves the branch back there. Branch deletion is undone by creating
//! the branch again at the commit it pointed to.

use std::path::Path;

use anyhow::{Result, bail};
use gix::ObjectId;

use crate::history::run;

/// Where HEAD points: the commit and, unless detached, the branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadState {
    pub head: Option<ObjectId>,
    pub branch: Option<String>,
}

pub fn head_state(workdir: &Path) -> Result<HeadState> {
    let text = |args: &[&str]| run(workdir, args).map(|o| String::from_utf8_lossy(&o).trim().to_string()).ok();
    let head = text(&["rev-parse", "-q", "--verify", "HEAD"]).and_then(|h| ObjectId::from_hex(h.as_bytes()).ok());
    let branch = text(&["symbolic-ref", "-q", "--short", "HEAD"]).filter(|b| !b.is_empty());
    Ok(HeadState { head, branch })
}

/// How to move the branch back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `reset --soft`: undo a commit, keeping its changes staged.
    Soft,
    /// `reset --mixed`: undo a "keep changes" reset; the working tree is untouched.
    Mixed,
    /// `reset --keep`: undo a merge, rebase, cherry-pick, revert or hard reset;
    /// uncommitted changes are kept (git refuses if they would be overwritten).
    Keep,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Undo {
    Reset { before: HeadState, after: HeadState, mode: Mode },
    RestoreBranch { name: String, id: ObjectId },
}

impl Undo {
    /// An undo for an operation that moved HEAD from `before` to `after`, if it did.
    pub fn for_head_change(before: HeadState, after: HeadState, mode: Mode) -> Option<Undo> {
        (before.head.is_some() && before != after).then_some(Undo::Reset { before, after, mode })
    }
}

/// After a commit was just made: undo it with `reset --soft HEAD^`.
pub fn last_commit_undo(workdir: &Path) -> Option<Undo> {
    let after = head_state(workdir).ok()?;
    let parent = run(workdir, &["rev-parse", "-q", "--verify", "HEAD^"]).ok()?;
    let parent = ObjectId::from_hex(String::from_utf8_lossy(&parent).trim().as_bytes()).ok()?;
    let before = HeadState { head: Some(parent), branch: after.branch.clone() };
    Undo::for_head_change(before, after, Mode::Soft)
}

/// Undo the operation. Refuses when the repository has moved on since.
pub fn apply(workdir: &Path, undo: &Undo) -> Result<()> {
    match undo {
        Undo::Reset { before, after, mode } => {
            let now = head_state(workdir)?;
            if now != *after {
                bail!("그 뒤로 저장소가 바뀌어 실행 취소할 수 없습니다. 작업 기록에서 원하는 시점을 골라 주세요.");
            }
            let Some(target) = before.head else { bail!("되돌아갈 커밋이 없습니다") };
            if before.branch != now.branch {
                bail!("브랜치가 바뀌어 실행 취소할 수 없습니다");
            }
            let flag = match mode {
                Mode::Soft => "--soft",
                Mode::Mixed => "--mixed",
                Mode::Keep => "--keep",
            };
            let t = target.to_string();
            run(workdir, &["reset", "-q", flag, &t]).map(|_| ())
        }
        Undo::RestoreBranch { name, id } => {
            let t = id.to_string();
            run(workdir, &["branch", name, &t]).map(|_| ())
        }
    }
}

/// Uncommitted changes to tracked files (untracked files are never touched by undo).
pub fn has_changes(workdir: &Path) -> bool {
    run(workdir, &["status", "--porcelain", "--untracked-files=no"]).is_ok_and(|o| !o.is_empty())
}

#[derive(Clone, Debug)]
pub struct ReflogEntry {
    pub id: ObjectId,
    /// When HEAD moved here (unix seconds).
    pub time: i64,
    /// What moved it, e.g. `commit: Fix login`, `checkout: moving from a to b`.
    pub message: String,
}

/// The last `n` positions of HEAD, newest first.
pub fn reflog(workdir: &Path, n: usize) -> Result<Vec<ReflogEntry>> {
    let n = format!("-n{n}");
    let out = match run(workdir, &["log", "-g", &n, "--date=unix", "--format=%H%x1f%gd%x1f%gs%x1e", "HEAD"]) {
        Ok(o) => o,
        // A new repository without any commit has no reflog.
        Err(_) if head_state(workdir).is_ok_and(|h| h.head.is_none()) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(parse_reflog(&out))
}

fn parse_reflog(out: &[u8]) -> Vec<ReflogEntry> {
    String::from_utf8_lossy(out)
        .split('\x1e')
        .filter_map(|rec| {
            let mut f = rec.trim_start_matches('\n').split('\x1f');
            let id = ObjectId::from_hex(f.next()?.as_bytes()).ok()?;
            // `HEAD@{1734567890}` with --date=unix.
            let time = f.next()?.rsplit_once('{').and_then(|(_, t)| t.trim_end_matches('}').parse().ok()).unwrap_or(0);
            Some(ReflogEntry { id, time, message: f.next().unwrap_or("").to_string() })
        })
        .collect()
}

/// Move the current branch to `rev`, keeping uncommitted changes (`reset --keep`).
pub fn reset_keep(workdir: &Path, rev: &str) -> Result<()> {
    run(workdir, &["reset", "-q", "--keep", rev]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflog_parse() {
        let out = b"1111111111111111111111111111111111111111\x1fHEAD@{1700000000}\x1fcommit: Fix\x1e\n2222222222222222222222222222222222222222\x1fHEAD@{1690000000}\x1fcheckout: moving from a to b\x1e\n";
        let r = parse_reflog(out);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].time, r[0].message.as_str()), (1700000000, "commit: Fix"));
        assert_eq!(r[1].message, "checkout: moving from a to b");
    }

    #[test]
    fn no_undo_without_change() {
        let id = ObjectId::from_hex(b"1111111111111111111111111111111111111111").unwrap();
        let s = HeadState { head: Some(id), branch: Some("main".into()) };
        assert!(Undo::for_head_change(s.clone(), s.clone(), Mode::Keep).is_none());
        let empty = HeadState { head: None, branch: Some("main".into()) };
        assert!(Undo::for_head_change(empty, s, Mode::Soft).is_none(), "nothing to go back to");
    }
}
