//! Find every git repository under a set of folders ("모든 저장소 등록").

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Folders never worth descending into (dependencies, build output, caches).
pub const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    "Pods",
    "vendor",
    "DerivedData",
    "Library",
    "Applications",
    "venv",
    "__pycache__",
    "bower_components",
    "Carthage",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoKind {
    /// A normal repository with its own `.git` folder.
    Normal,
    /// A linked working tree (`.git` file pointing into another repository).
    Worktree,
    /// A repository without a working tree (cannot be opened as a tab).
    Bare,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub kind: RepoKind,
}

/// Shared with the UI: progress counters and a cancel flag.
#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub folders: AtomicUsize,
    pub found: AtomicUsize,
}

/// What `dir` is, if it is a repository.
pub fn classify(dir: &Path) -> Option<RepoKind> {
    let dot = dir.join(".git");
    if dot.is_dir() {
        return Some(RepoKind::Normal);
    }
    if dot.is_file() {
        let text = std::fs::read_to_string(&dot).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim().replace('\\', "/");
        // Submodules point into `.git/modules/`; they belong to their parent.
        return target.contains("/worktrees/").then_some(RepoKind::Worktree);
    }
    let bare = dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir();
    bare.then_some(RepoKind::Bare)
}

/// Repositories in `roots`, up to `max_depth` folders below each root
/// (0 = the root itself only). Does not look inside a repository, skips hidden
/// folders, symlinks and [`SKIP_DIRS`]. Sorted by path, without duplicates.
pub fn find_repos(roots: &[PathBuf], max_depth: usize, progress: &Progress) -> Vec<Found> {
    let mut out = Vec::new();
    for root in roots {
        walk(root, 0, max_depth, progress, &mut out);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

fn walk(dir: &Path, depth: usize, max_depth: usize, progress: &Progress, out: &mut Vec<Found>) {
    if progress.cancel.load(Ordering::Relaxed) {
        return;
    }
    progress.folders.fetch_add(1, Ordering::Relaxed);
    if let Some(kind) = classify(dir) {
        out.push(Found { path: dir.to_path_buf(), kind });
        progress.found.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if depth >= max_depth {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref())
        })
        .map(|e| e.path())
        .collect();
    subdirs.sort();
    for d in subdirs {
        walk(&d, depth + 1, max_depth, progress, out);
    }
}

/// Usual places people keep repositories, relative to the home folder.
pub const COMMON_ROOTS: &[&str] =
    &["development", "projects", "Documents/GitHub", "src", "code", "work", "workspace", "dev", "repos", "git"];

/// The [`COMMON_ROOTS`] that exist under `home`.
pub fn suggested_roots(home: &Path) -> Vec<PathBuf> {
    COMMON_ROOTS.iter().map(|d| home.join(d)).filter(|p| p.is_dir()).collect()
}
