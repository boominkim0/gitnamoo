//! Worktrees, outside-change detection and repository discovery against real
//! git repositories in temporary folders.

use std::path::{Path, PathBuf};
use std::process::Command;

use gitnamoo_core::scan::{self, Progress, RepoKind};
use gitnamoo_core::watch::{self, Stamp};
use gitnamoo_core::worktree;

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").current_dir(dir).args(args).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-agents-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    worktree::canonical(&dir)
}

fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    sh(dir, &["init", "-q", "-b", "main"]);
    sh(dir, &["config", "user.name", "T"]);
    sh(dir, &["config", "user.email", "t@example.com"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-qm", "init"]);
}

#[test]
fn worktree_list_remove_prune() {
    let root = temp_dir("wt");
    let main = root.join("main");
    init_repo(&main);
    let wt = root.join("wt-feature");
    sh(&main, &["worktree", "add", "-q", "-b", "claude/feature", wt.to_str().unwrap()]);

    let list = worktree::list(&main).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].is_main);
    assert_eq!(list[1].branch.as_deref(), Some("claude/feature"));
    assert_eq!(worktree::main_of(&list, &main), None);
    assert_eq!(worktree::main_of(&list, &wt).map(|p| worktree::canonical(&p)), Some(main.clone()));
    let holder = worktree::holder_of(&list, "claude/feature", &main).unwrap();
    assert_eq!(worktree::canonical(&holder.path), wt);
    assert!(worktree::holder_of(&list, "main", &main).is_none());

    // A dirty worktree is only removed with force.
    std::fs::write(wt.join("a.txt"), "dirty\n").unwrap();
    assert!(worktree::remove(&main, &wt, false).is_err());
    worktree::remove(&main, &wt, true).unwrap();
    assert_eq!(worktree::list(&main).unwrap().len(), 1);

    // A worktree whose folder vanished is prunable until pruned.
    let gone = root.join("wt-gone");
    sh(&main, &["worktree", "add", "-q", "--detach", gone.to_str().unwrap()]);
    std::fs::remove_dir_all(&gone).unwrap();
    assert!(worktree::list(&main).unwrap()[1].prunable.is_some());
    worktree::prune(&main).unwrap();
    assert_eq!(worktree::list(&main).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stamp_notices_outside_changes() {
    let root = temp_dir("watch");
    let repo = root.join("r");
    init_repo(&repo);
    let paths = watch::resolve(&repo).unwrap();
    assert_eq!(paths.git_dir, paths.common_dir);
    let s0 = Stamp::take(&paths);
    assert_eq!(s0, Stamp::take(&paths), "stable without changes");

    // A new branch (in a sub-folder, like AI agents' `claude/...`).
    sh(&repo, &["branch", "claude/task-1"]);
    let s1 = Stamp::take(&paths);
    assert_ne!(s0.refs, s1.refs);

    // Staging changes only the index.
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    let f0 = watch::status_fingerprint(&repo).unwrap();
    sh(&repo, &["add", "b.txt"]);
    let s2 = Stamp::take(&paths);
    assert_eq!(s1.refs, s2.refs);
    assert_ne!(s1.index, s2.index);
    assert_ne!(f0, watch::status_fingerprint(&repo).unwrap());

    // Polling status must not touch the index itself.
    let before = Stamp::take(&paths);
    watch::status_fingerprint(&repo).unwrap();
    assert_eq!(before, Stamp::take(&paths));

    // A commit moves HEAD's branch.
    sh(&repo, &["commit", "-qm", "b"]);
    assert_ne!(s2.refs, Stamp::take(&paths).refs);

    // Editing a file that is already modified still changes the fingerprint.
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();
    let f1 = watch::status_fingerprint(&repo).unwrap();
    std::fs::write(repo.join("a.txt"), "three, longer\n").unwrap();
    assert_ne!(f1, watch::status_fingerprint(&repo).unwrap());

    // Linked worktree: own HEAD/index, shared refs.
    let wt = root.join("wt");
    sh(&repo, &["worktree", "add", "-q", "-b", "codex/x", wt.to_str().unwrap()]);
    let wp = watch::resolve(&wt).unwrap();
    assert_ne!(wp.git_dir, wp.common_dir);
    assert_eq!(worktree::canonical(&wp.common_dir), worktree::canonical(&paths.common_dir));
    let w0 = Stamp::take(&wp);
    sh(&repo, &["branch", "feat/shared"]);
    assert_ne!(w0.refs, Stamp::take(&wp).refs, "branch made in the main tree shows up in the worktree");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn find_repos_kinds_depth_and_skips() {
    let root = temp_dir("scan");
    init_repo(&root.join("a"));
    init_repo(&root.join("group/b"));
    init_repo(&root.join("deep/1/2/3/c"));
    init_repo(&root.join("node_modules/pkg"));
    init_repo(&root.join(".hidden/h"));
    sh(&root.join("a"), &["worktree", "add", "-q", "-b", "claude/t", root.join("a-task").to_str().unwrap()]);
    sh(&root, &["clone", "-q", "--bare", root.join("a").to_str().unwrap(), root.join("server.git").to_str().unwrap()]);
    // A nested repository inside a found one is not listed.
    init_repo(&root.join("a/nested"));

    let p = Progress::default();
    let found = scan::find_repos(std::slice::from_ref(&root), 4, &p);
    let rel: Vec<(String, RepoKind)> = found
        .iter()
        .map(|f| (f.path.strip_prefix(&root).unwrap().display().to_string(), f.kind))
        .collect();
    assert_eq!(
        rel,
        vec![
            ("a".to_string(), RepoKind::Normal),
            ("a-task".to_string(), RepoKind::Worktree),
            ("group/b".to_string(), RepoKind::Normal),
            ("server.git".to_string(), RepoKind::Bare),
        ]
    );
    assert_eq!(p.found.load(std::sync::atomic::Ordering::Relaxed), 4);
    assert!(p.folders.load(std::sync::atomic::Ordering::Relaxed) > 4);

    // Deeper search reaches deep/1/2/3/c (5 levels below the root).
    let deep = scan::find_repos(std::slice::from_ref(&root), 5, &Progress::default());
    assert!(deep.iter().any(|f| f.path.ends_with("deep/1/2/3/c")));

    // Cancelled before starting: nothing.
    let cancelled = Progress::default();
    cancelled.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(scan::find_repos(std::slice::from_ref(&root), 4, &cancelled).is_empty());

    // Suggestions only list folders that exist.
    std::fs::create_dir_all(root.join("home/development")).unwrap();
    std::fs::create_dir_all(root.join("home/Documents/GitHub")).unwrap();
    let s = scan::suggested_roots(&root.join("home"));
    assert_eq!(s, vec![root.join("home/development"), root.join("home/Documents/GitHub")]);
    let _ = std::fs::remove_dir_all(&root);
}
