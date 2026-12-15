//! End-to-end checks of the working-tree operations against a real git repository.

use std::path::{Path, PathBuf};
use std::process::Command;

use gitnamoo_core::cli::{self, ChangeKind};

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").current_dir(dir).args(args).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

fn temp_repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    sh(&dir, &["config", "user.name", "T"]);
    sh(&dir, &["config", "user.email", "t@example.com"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "init"]);
    dir
}

#[test]
fn stage_unstage_commit() {
    let dir = temp_repo("commit");
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    std::fs::write(dir.join("new.txt"), "new\n").unwrap();

    let st = cli::status(&dir).unwrap();
    assert_eq!(st.len(), 2);
    let new = st.iter().find(|e| e.path == "new.txt").unwrap();
    assert_eq!(new.unstaged, Some(ChangeKind::Untracked));
    let d = cli::working_diff(&dir, "new.txt", false, true).unwrap();
    assert!(d.lines.iter().any(|l| &*l.text == "new"));

    cli::stage(&dir, &["a.txt".into()]).unwrap();
    let a = cli::status(&dir).unwrap().into_iter().find(|e| e.path == "a.txt").unwrap();
    assert_eq!((a.staged, a.unstaged), (Some(ChangeKind::Modified), None));
    assert!(!cli::working_diff(&dir, "a.txt", true, false).unwrap().lines.is_empty());

    cli::unstage(&dir, &["a.txt".into()]).unwrap();
    let a = cli::status(&dir).unwrap().into_iter().find(|e| e.path == "a.txt").unwrap();
    assert_eq!(a.staged, None);

    cli::stage_all(&dir).unwrap();
    assert!(cli::status(&dir).unwrap().iter().all(|e| e.staged.is_some() && e.unstaged.is_none()));
    assert!(cli::commit(&dir, "  ").is_err());
    cli::commit(&dir, "두 번째 커밋").unwrap();
    assert!(cli::status(&dir).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stash_roundtrip() {
    let dir = temp_repo("stash");
    assert!(cli::stash(&dir).is_err(), "nothing to stash");
    std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
    std::fs::write(dir.join("u.txt"), "untracked\n").unwrap();
    cli::stash(&dir).unwrap();
    assert!(cli::status(&dir).unwrap().is_empty(), "stash includes untracked");

    let list = cli::stashes(&dir).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "stash@{0}");

    cli::stash_apply(&dir, "stash@{0}").unwrap();
    assert_eq!(cli::status(&dir).unwrap().len(), 2);
    assert_eq!(cli::stashes(&dir).unwrap().len(), 1, "apply keeps the stash");
    sh(&dir, &["checkout", "--", "."]);
    sh(&dir, &["clean", "-fdq"]);

    cli::stash_pop(&dir, "stash@{0}").unwrap();
    assert!(cli::stashes(&dir).unwrap().is_empty(), "pop removes it");
    cli::stash(&dir).unwrap();
    cli::stash_drop(&dir, "stash@{0}").unwrap();
    assert!(cli::stashes(&dir).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stash_rows_branch_off_their_base() {
    let dir = temp_repo("stash-graph");
    // init <- second; stash made on `second`, then a newer commit on top.
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    sh(&dir, &["commit", "-qam", "second"]);
    std::fs::write(dir.join("a.txt"), "wip\n").unwrap();
    cli::stash(&dir).unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "third"]);

    let repo = gitnamoo_core::Repo::open(&dir).unwrap();
    let refs = repo.refs().unwrap();
    let stashes: Vec<_> = cli::stashes(&dir).unwrap().into_iter().map(|s| (s.id, s.name)).collect();
    let h = repo.load_history(&refs, &stashes).unwrap();

    // Stash helper commits (index snapshot) are not rows: 3 commits + 1 stash.
    assert_eq!(h.len(), 4);
    let stash_row = (0..h.len()).find(|&r| h.is_stash(r)).expect("stash row");
    let parents = &h.parents[stash_row];
    assert_eq!(parents.len(), 1, "only the base commit is a parent");
    let base = parents[0] as usize;
    assert!(base > stash_row, "stash is drawn above the commit it was made on");
    let base_summary = repo.detail(h.ids[base]).unwrap().message;
    assert_eq!(base_summary, "second");
    // The stash row is not part of HEAD's history.
    assert!(!h.is_on_head(stash_row));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn branch_operations() {
    let dir = temp_repo("branches");
    cli::create_branch(&dir, "feature", "main", false).unwrap();
    cli::rename_branch(&dir, "feature", "feature-2").unwrap();
    cli::create_branch(&dir, "work", "main", true).unwrap();
    std::fs::write(dir.join("w.txt"), "w\n").unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "work"]);
    sh(&dir, &["switch", "-q", "main"]);
    // Unmerged: plain delete is refused, force works.
    assert!(cli::delete_branch(&dir, "work", false).is_err());
    cli::merge(&dir, "work").unwrap();
    cli::delete_branch(&dir, "work", false).unwrap();
    cli::delete_branch(&dir, "feature-2", false).unwrap();
    let out = Command::new("git").current_dir(&dir).args(["branch", "--format=%(refname:short)"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "main");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repo_overview() {
    let dir = temp_repo("overview");
    sh(&dir, &["remote", "add", "origin", "https://example.com/demo.git"]);
    std::fs::write(dir.join("new.txt"), "x").unwrap();
    let o = cli::overview(&dir);
    assert_eq!(o.branch.as_deref(), Some("main"));
    assert_eq!(o.last_commit.as_ref().map(|c| c.0.as_str()), Some("init"));
    assert_eq!(o.remotes, vec![("origin".to_string(), "https://example.com/demo.git".to_string())]);
    assert_eq!(o.changes, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

fn head_subject(dir: &Path) -> String {
    let out = Command::new("git").current_dir(dir).args(["log", "-1", "--format=%s"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn rev(dir: &Path, r: &str) -> String {
    let out = Command::new("git").current_dir(dir).args(["rev-parse", r]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn cherry_pick_revert_reset() {
    let dir = temp_repo("pick");
    cli::create_branch(&dir, "side", "main", true).unwrap();
    for (f, m) in [("x.txt", "add x"), ("y.txt", "add y")] {
        std::fs::write(dir.join(f), f).unwrap();
        sh(&dir, &["add", "-A"]);
        sh(&dir, &["commit", "-qm", m]);
    }
    let (x, y) = (rev(&dir, "side~1"), rev(&dir, "side"));
    sh(&dir, &["switch", "-q", "main"]);

    // Oldest first keeps the original order.
    cli::cherry_pick(&dir, &[x.clone(), y.clone()]).unwrap();
    assert_eq!(head_subject(&dir), "add y");
    assert!(dir.join("x.txt").exists() && dir.join("y.txt").exists());

    // Revert newest first.
    let (px, py) = (rev(&dir, "HEAD~1"), rev(&dir, "HEAD"));
    cli::revert(&dir, &[py, px]).unwrap();
    assert!(head_subject(&dir).starts_with("Revert \"add x\""));
    assert!(!dir.join("x.txt").exists());

    // Hard reset back to the initial commit discards everything after it.
    let init = rev(&dir, "HEAD~4");
    cli::reset(&dir, &init, cli::ResetMode::Hard).unwrap();
    assert_eq!(head_subject(&dir), "init");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stash_rename_keeps_contents() {
    let dir = temp_repo("stash-rename");
    std::fs::write(dir.join("a.txt"), "first\n").unwrap();
    cli::stash(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "second\n").unwrap();
    cli::stash(&dir).unwrap();
    // Rename the older one (stash@{1}).
    let list = cli::stashes(&dir).unwrap();
    let old = list[1].clone();
    cli::stash_rename(&dir, &old, "On main: 새 이름").unwrap();
    let list = cli::stashes(&dir).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].message, "On main: 새 이름");
    assert_eq!(list[0].id, old.id, "same stash commit, so same contents");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn worktree_against_commit() {
    let dir = temp_repo("wt-vs-commit");
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    sh(&dir, &["commit", "-qam", "three lines"]);
    let head = rev(&dir, "HEAD");
    let head = gitnamoo_core::ObjectId::from_hex(head.as_bytes()).unwrap();
    // Unchanged: empty diff.
    assert!(cli::worktree_vs_commit(&dir, head, "a.txt").unwrap().lines.is_empty());
    std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    let d = cli::worktree_vs_commit(&dir, head, "a.txt").unwrap();
    use cli::LineKind::*;
    let kinds: Vec<_> = d.lines.iter().filter(|l| matches!(l.kind, Context | Added)).map(|l| (l.kind, l.new_no, &*l.text)).collect();
    assert_eq!(kinds, vec![(Context, Some(1), "one"), (Added, Some(2), "TWO"), (Context, Some(3), "three")]);
    let _ = std::fs::remove_dir_all(&dir);
}
