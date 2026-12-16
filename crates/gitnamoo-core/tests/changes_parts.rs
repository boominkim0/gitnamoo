//! Partial staging, amend and conflict resolution against real git repositories.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use gitnamoo_core::conflict::{self, ConflictKind, Operation, Pick, Side};
use gitnamoo_core::stage_parts::{self, ApplyTo, Patch, RowTarget};

fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn sh(dir: &Path, args: &[&str]) {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// `sh` that is allowed to fail (a merge that stops on a conflict).
fn sh_any(dir: &Path, args: &[&str]) {
    let _ = Command::new("git").current_dir(dir).args(args).output().unwrap();
}

fn temp_repo(name: &str, content: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-parts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    sh(&dir, &["config", "user.name", "T"]);
    sh(&dir, &["config", "user.email", "t@example.com"]);
    sh(&dir, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("f.txt"), content).unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "init"]);
    dir
}

const BASE: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n18\n19\n20\n";

fn edited() -> String {
    BASE.replacen("\n2\n", "\ntwo\n", 1).replacen("18\n", "eighteen\nnew\n", 1)
}

fn patch(dir: &Path, staged: bool) -> Patch {
    let (_, p) = stage_parts::load(dir, "f.txt", staged).unwrap();
    p.expect("partial patch")
}

fn index_file(dir: &Path) -> String {
    git_out(dir, &["show", ":f.txt"])
}

#[test]
fn stage_and_unstage_one_hunk() {
    let dir = temp_repo("hunk", BASE);
    std::fs::write(dir.join("f.txt"), edited()).unwrap();
    let p = patch(&dir, false);
    assert_eq!(p.hunks.len(), 2);

    stage_parts::apply(&dir, &p.hunk_patch(1).unwrap(), ApplyTo::Stage).unwrap();
    let idx = index_file(&dir);
    assert!(idx.contains("eighteen\nnew\n") && idx.contains("\n2\n"), "{idx}");

    let staged = patch(&dir, true);
    assert_eq!(staged.hunks.len(), 1);
    stage_parts::apply(&dir, &staged.hunk_patch(0).unwrap(), ApplyTo::Unstage).unwrap();
    assert_eq!(index_file(&dir), BASE);
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), edited(), "worktree untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage_selected_lines_then_unstage_some() {
    let dir = temp_repo("lines", BASE);
    std::fs::write(dir.join("f.txt"), edited()).unwrap();
    let (diff, p) = stage_parts::load(&dir, "f.txt", false).unwrap();
    let p = p.unwrap();
    let targets = stage_parts::row_targets(&diff);
    // Pick the "+new" row only (second hunk).
    let row = diff.lines.iter().position(|l| &*l.text == "new").unwrap();
    let RowTarget::Line(h, l) = targets[row] else { panic!("{:?}", targets[row]) };
    // And the "-2" row from the first hunk.
    let row2 = diff.lines.iter().position(|l| &*l.text == "2" && l.kind == gitnamoo_core::cli::LineKind::Removed).unwrap();
    let RowTarget::Line(h2, l2) = targets[row2] else { panic!() };
    let sel: BTreeSet<_> = [(h, l), (h2, l2)].into_iter().collect();
    stage_parts::apply(&dir, &p.lines_patch(&sel, false).unwrap(), ApplyTo::Stage).unwrap();
    let idx = index_file(&dir);
    let want: String = BASE
        .lines()
        .filter(|l| *l != "2")
        .flat_map(|l| if l == "18" { vec!["18", "new"] } else { vec![l] })
        .map(|l| format!("{l}\n"))
        .collect();
    assert_eq!(idx, want);

    // Unstage just the removal of "2" again.
    let (sdiff, sp) = stage_parts::load(&dir, "f.txt", true).unwrap();
    let sp = sp.unwrap();
    let st = stage_parts::row_targets(&sdiff);
    let r = sdiff.lines.iter().position(|l| &*l.text == "2" && l.kind == gitnamoo_core::cli::LineKind::Removed).unwrap();
    let RowTarget::Line(h, l) = st[r] else { panic!() };
    let sel: BTreeSet<_> = [(h, l)].into_iter().collect();
    stage_parts::apply(&dir, &sp.lines_patch(&sel, true).unwrap(), ApplyTo::Unstage).unwrap();
    assert_eq!(index_file(&dir), BASE.replacen("18\n", "18\nnew\n", 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn discard_one_hunk_from_worktree() {
    let dir = temp_repo("discard", BASE);
    std::fs::write(dir.join("f.txt"), edited()).unwrap();
    let p = patch(&dir, false);
    stage_parts::apply(&dir, &p.hunk_patch(0).unwrap(), ApplyTo::Discard).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), BASE.replacen("18\n", "eighteen\nnew\n", 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_files_are_whole_file_only() {
    let dir = temp_repo("newfile", BASE);
    std::fs::write(dir.join("n.txt"), "x\n").unwrap();
    sh(&dir, &["add", "n.txt"]);
    let (_, p) = stage_parts::load(&dir, "n.txt", true).unwrap();
    assert!(p.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn amend_last_commit() {
    let dir = temp_repo("amend", BASE);
    assert_eq!(stage_parts::last_commit_message(&dir).unwrap(), "init");
    assert!(!stage_parts::head_is_pushed(&dir));
    std::fs::write(dir.join("f.txt"), "changed\n").unwrap();
    sh(&dir, &["add", "-A"]);
    assert!(stage_parts::commit_amend(&dir, " ").is_err());
    stage_parts::commit_amend(&dir, "처음\n\n설명").unwrap();
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]).trim(), "1");
    assert_eq!(stage_parts::last_commit_message(&dir).unwrap(), "처음\n\n설명");
    assert_eq!(git_out(&dir, &["show", "HEAD:f.txt"]), "changed\n");

    // A remote-tracking ref containing HEAD marks it as pushed.
    sh(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    assert!(stage_parts::head_is_pushed(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Repo where merging `feature` into `main` conflicts in f.txt.
fn conflicted(name: &str) -> PathBuf {
    let dir = temp_repo(name, "a\nshared\nz\n");
    sh(&dir, &["switch", "-q", "-c", "feature"]);
    std::fs::write(dir.join("f.txt"), "a\ntheirs\nz\n").unwrap();
    sh(&dir, &["commit", "-qam", "feature"]);
    sh(&dir, &["switch", "-q", "main"]);
    std::fs::write(dir.join("f.txt"), "a\nmine\nz\n").unwrap();
    sh(&dir, &["commit", "-qam", "main"]);
    dir
}

#[test]
fn merge_conflict_pick_region_and_continue() {
    let dir = conflicted("merge");
    sh_any(&dir, &["merge", "feature"]);
    let st = conflict::state(&dir).unwrap();
    assert_eq!(st.op, Some(Operation::Merge));
    assert_eq!(st.files.len(), 1);
    assert_eq!(st.files[0].kind, ConflictKind::BothModified);

    conflict::pick_region(&dir, "f.txt", 0, Pick::Both).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "a\nmine\ntheirs\nz\n");
    assert!(conflict::pick_region(&dir, "f.txt", 0, Pick::Ours).is_err(), "no region left");
    conflict::mark_resolved(&dir, "f.txt").unwrap();
    assert!(conflict::conflicts(&dir).unwrap().is_empty());
    conflict::continue_op(&dir, Operation::Merge).unwrap();
    assert_eq!(conflict::operation(&dir), None);
    assert_eq!(git_out(&dir, &["rev-list", "--count", "HEAD"]).trim(), "4", "merge commit made");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn take_theirs_and_abort() {
    let dir = conflicted("theirs");
    sh_any(&dir, &["merge", "feature"]);
    conflict::take_side(&dir, "f.txt", Side::Theirs).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "a\ntheirs\nz\n");
    assert!(conflict::conflicts(&dir).unwrap().is_empty());
    conflict::abort_op(&dir, Operation::Merge).unwrap();
    assert_eq!(conflict::operation(&dir), None);
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "a\nmine\nz\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deleted_side_removes_file() {
    let dir = temp_repo("deleted", "a\nshared\nz\n");
    sh(&dir, &["switch", "-q", "-c", "feature"]);
    sh(&dir, &["rm", "-q", "f.txt"]);
    sh(&dir, &["commit", "-qm", "delete"]);
    sh(&dir, &["switch", "-q", "main"]);
    std::fs::write(dir.join("f.txt"), "a\nmine\nz\n").unwrap();
    sh(&dir, &["commit", "-qam", "main"]);
    sh_any(&dir, &["merge", "feature"]);
    let st = conflict::state(&dir).unwrap();
    assert_eq!(st.files[0].kind, ConflictKind::DeletedByThem);
    conflict::take_side(&dir, "f.txt", Side::Theirs).unwrap();
    assert!(!dir.join("f.txt").exists());
    assert!(conflict::conflicts(&dir).unwrap().is_empty());
    conflict::continue_op(&dir, Operation::Merge).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rebase_conflict_progress_and_continue() {
    let dir = conflicted("rebase");
    sh(&dir, &["switch", "-q", "feature"]);
    sh_any(&dir, &["rebase", "main"]);
    let op = conflict::operation(&dir);
    assert!(matches!(op, Some(Operation::Rebase { done: 1, total: 1 })), "{op:?}");
    // During a rebase "ours" is main (being rebased onto).
    conflict::take_side(&dir, "f.txt", Side::Ours).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "a\nmine\nz\n");
    std::fs::write(dir.join("f.txt"), "a\nmine and theirs\nz\n").unwrap();
    conflict::mark_resolved(&dir, "f.txt").unwrap();
    conflict::continue_op(&dir, op.unwrap()).unwrap();
    assert_eq!(conflict::operation(&dir), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cherry_pick_conflict_is_detected() {
    let dir = conflicted("pick");
    sh_any(&dir, &["cherry-pick", "feature"]);
    assert_eq!(conflict::operation(&dir), Some(Operation::CherryPick));
    conflict::abort_op(&dir, Operation::CherryPick).unwrap();
    assert_eq!(conflict::operation(&dir), None);
    let _ = std::fs::remove_dir_all(&dir);
}
