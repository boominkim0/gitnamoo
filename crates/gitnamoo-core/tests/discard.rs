//! "버리기" in 작업사항: throw away unstaged changes, keep staged ones.

use std::path::{Path, PathBuf};
use std::process::Command;

use gitnamoo_core::cli;

fn sh(dir: &Path, args: &[&str]) {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn temp_repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-discard-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    sh(&dir, &["config", "user.name", "T"]);
    sh(&dir, &["config", "user.email", "t@example.com"]);
    sh(&dir, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("src/b.txt"), "b\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "init"]);
    dir
}

fn read(dir: &Path, f: &str) -> String {
    std::fs::read_to_string(dir.join(f)).unwrap()
}

#[test]
fn discards_modified_and_untracked_files() {
    let dir = temp_repo("files");
    std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
    std::fs::write(dir.join("new.txt"), "new\n").unwrap();
    cli::discard(&dir, &["a.txt".into(), "new.txt".into()]).unwrap();
    assert_eq!(read(&dir, "a.txt"), "a\n");
    assert!(!dir.join("new.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keeps_staged_content_and_ignored_files() {
    let dir = temp_repo("staged");
    std::fs::write(dir.join("a.txt"), "staged\n").unwrap();
    sh(&dir, &["add", "a.txt"]);
    std::fs::write(dir.join("a.txt"), "staged\nthen more\n").unwrap();
    std::fs::write(dir.join("src/debug.log"), "x\n").unwrap();
    std::fs::write(dir.join("src/b.txt"), "edited\n").unwrap();
    std::fs::create_dir_all(dir.join("src/newdir")).unwrap();
    std::fs::write(dir.join("src/newdir/c.txt"), "c\n").unwrap();
    // A file and a whole folder at once.
    cli::discard(&dir, &["a.txt".into(), "src".into()]).unwrap();
    assert_eq!(read(&dir, "a.txt"), "staged\n", "back to the staged content");
    assert_eq!(read(&dir, "src/b.txt"), "b\n");
    assert!(!dir.join("src/newdir").exists(), "untracked folder removed");
    assert!(dir.join("src/debug.log").exists(), "ignored file kept");
    let _ = std::fs::remove_dir_all(&dir);
}
