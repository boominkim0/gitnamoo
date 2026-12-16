//! Cheap change detection for a repository edited from outside the app
//! (terminal, editor, AI agents): compare file times and sizes of the git
//! metadata instead of reloading the history on a timer.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::worktree::git;

/// Where a working tree keeps its git data. In a linked worktree `git_dir` is
/// `<main>/.git/worktrees/<name>` and refs live in `common_dir`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitPaths {
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
}

/// Resolve `.git` (folder, or `gitdir:` file of a linked worktree) without running git.
pub fn resolve(workdir: &Path) -> Option<GitPaths> {
    let dot = workdir.join(".git");
    let git_dir = if dot.is_dir() {
        dot
    } else {
        let text = std::fs::read_to_string(&dot).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim();
        let p = PathBuf::from(target);
        if p.is_absolute() { p } else { workdir.join(p) }
    };
    let common_dir = match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(t) => {
            let p = PathBuf::from(t.trim());
            if p.is_absolute() { p } else { git_dir.join(p) }
        }
        Err(_) => git_dir.clone(),
    };
    Some(GitPaths { git_dir, common_dir })
}

/// Fingerprints of the parts of `.git` that matter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    /// HEAD, refs, packed-refs, reflog, worktree list: the history or branches changed.
    pub refs: u64,
    /// The index: something was staged, committed or checked out.
    pub index: u64,
}

impl Stamp {
    pub fn take(paths: &GitPaths) -> Self {
        let mut refs = DefaultHasher::new();
        for f in ["HEAD", "logs/HEAD", "MERGE_HEAD", "REBASE_HEAD"] {
            stat(&paths.git_dir.join(f)).hash(&mut refs);
        }
        stat(&paths.common_dir.join("packed-refs")).hash(&mut refs);
        // Refs are replaced by rename (`x.lock` → `x`), which touches the
        // folder's time: walking the folders is enough and cheap.
        walk_dirs(&paths.common_dir.join("refs"), &mut refs);
        // Worktrees added or removed, or switched to another branch (their
        // index is left out: staging in another worktree changes nothing here).
        let wts = paths.common_dir.join("worktrees");
        stat(&wts).hash(&mut refs);
        let mut heads: Vec<PathBuf> = std::fs::read_dir(&wts)
            .map(|it| it.flatten().map(|e| e.path().join("HEAD")).collect())
            .unwrap_or_default();
        heads.sort();
        for h in heads {
            stat(&h).hash(&mut refs);
        }
        let mut index = DefaultHasher::new();
        stat(&paths.git_dir.join("index")).hash(&mut index);
        Stamp { refs: refs.finish(), index: index.finish() }
    }
}

fn stat(p: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn walk_dirs(dir: &Path, h: &mut DefaultHasher) {
    stat(dir).hash(h);
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    subdirs.sort();
    for d in subdirs {
        d.hash(h);
        walk_dirs(&d, h);
    }
}

/// Hash of `git status` (tracked and untracked files). Uses
/// `--no-optional-locks` so polling never rewrites the index itself.
pub fn status_fingerprint(workdir: &Path) -> Option<u64> {
    let out = git(workdir, &["--no-optional-locks", "status", "--porcelain=v1", "-z", "--untracked-files=normal"]).ok()?;
    let mut h = DefaultHasher::new();
    out.hash(&mut h);
    // Also notice further edits to a file that was already changed.
    for entry in out.split(|b| *b == 0).filter(|e| e.len() > 3) {
        let path = String::from_utf8_lossy(&entry[3..]);
        stat(&workdir.join(path.as_ref())).hash(&mut h);
    }
    Some(h.finish())
}
