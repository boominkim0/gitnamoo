//! Linked working trees (`git worktree`): AI agents such as Claude Code and
//! Codex create one per task, so the app lists them and opens them as tabs.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

use crate::cli::no_window;

/// One entry of `git worktree list --porcelain`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// Commit checked out (full hex), if any.
    pub head: Option<String>,
    /// Short branch name (`feat/x`), `None` when detached or bare.
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    /// `Some(reason)` (possibly empty) when locked against pruning.
    pub locked: Option<String>,
    /// `Some(reason)` when git would remove it on `git worktree prune`.
    pub prunable: Option<String>,
    /// The first entry: the repository's main working tree.
    pub is_main: bool,
}

pub(crate) fn git(workdir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut c = Command::new("git");
    no_window(&mut c);
    let out = c
        .current_dir(workdir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), err.trim());
    }
    Ok(out.stdout)
}

/// All working trees of the repository at `workdir` (main one first).
pub fn list(workdir: &Path) -> Result<Vec<Worktree>> {
    let out = git(workdir, &["worktree", "list", "--porcelain"])?;
    Ok(parse_porcelain(&String::from_utf8_lossy(&out)))
}

pub fn parse_porcelain(text: &str) -> Vec<Worktree> {
    let mut out: Vec<Worktree> = Vec::new();
    let mut cur: Option<Worktree> = None;
    for line in text.lines() {
        if line.is_empty() {
            out.extend(cur.take());
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            out.extend(cur.take());
            cur = Some(Worktree { path: PathBuf::from(value), ..Default::default() });
            continue;
        }
        let Some(w) = cur.as_mut() else { continue };
        match key {
            "HEAD" => w.head = Some(value.to_string()),
            "branch" => w.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).to_string()),
            "detached" => w.detached = true,
            "bare" => w.bare = true,
            "locked" => w.locked = Some(value.to_string()),
            "prunable" => w.prunable = Some(value.to_string()),
            _ => {}
        }
    }
    out.extend(cur);
    if let Some(first) = out.first_mut() {
        first.is_main = true;
    }
    out
}

/// `git worktree remove`; `force` also discards changes in it.
pub fn remove(workdir: &Path, path: &Path, force: bool) -> Result<()> {
    let p = path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&p);
    git(workdir, &args).map(|_| ())
}

/// `git worktree prune`: forget working trees whose folders are gone.
pub fn prune(workdir: &Path) -> Result<()> {
    git(workdir, &["worktree", "prune"]).map(|_| ())
}

/// For a linked working tree, the main working tree's folder; `None` for the
/// main one itself (or a bare repository).
pub fn main_of(worktrees: &[Worktree], workdir: &Path) -> Option<PathBuf> {
    let main = worktrees.first().filter(|w| w.is_main && !w.bare)?;
    let here = canonical(workdir);
    if canonical(&main.path) == here || !worktrees.iter().any(|w| canonical(&w.path) == here) {
        return None;
    }
    Some(main.path.clone())
}

/// The working tree (other than `workdir`) that has `branch` checked out.
pub fn holder_of<'a>(worktrees: &'a [Worktree], branch: &str, workdir: &Path) -> Option<&'a Worktree> {
    let here = canonical(workdir);
    worktrees.iter().find(|w| w.branch.as_deref() == Some(branch) && canonical(&w.path) != here)
}

pub fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain() {
        let text = "worktree /r/main\nHEAD abc\nbranch refs/heads/main\n\n\
                    worktree /r/wt\nHEAD def\nbranch refs/heads/claude/fix-x\nlocked agent busy\n\n\
                    worktree /r/gone\nHEAD 123\ndetached\nprunable gitdir file points to non-existent location\n\n";
        let w = parse_porcelain(text);
        assert_eq!(w.len(), 3);
        assert!(w[0].is_main && !w[1].is_main);
        assert_eq!(w[1].branch.as_deref(), Some("claude/fix-x"));
        assert_eq!(w[1].locked.as_deref(), Some("agent busy"));
        assert!(w[2].detached && w[2].branch.is_none());
        assert!(w[2].prunable.is_some());
    }
}
