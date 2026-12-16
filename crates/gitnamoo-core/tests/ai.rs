//! AI tool runner and the git reads that feed it, with stand-in commands
//! (`cat`, `sleep`) instead of a real AI tool.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gitnamoo_core::ai::{self, AiConfig, Cancel, Provider};

fn sh(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").current_dir(dir).args(args).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

fn temp_repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-ai-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    sh(&dir, &["config", "user.name", "T"]);
    sh(&dir, &["config", "user.email", "t@example.com"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    sh(&dir, &["add", "-A"]);
    sh(&dir, &["commit", "-qm", "feat: 첫 커밋"]);
    dir
}

fn custom(cmd: &str) -> AiConfig {
    AiConfig { provider: Provider::Custom, model: String::new(), custom: cmd.into() }
}

#[cfg(unix)]
#[test]
fn custom_command_gets_prompt_on_stdin() {
    let dir = temp_repo("stdin");
    // A large prompt goes through stdin, not arguments.
    let prompt = format!("```\n{}\n```", "가".repeat(200_000));
    let out = ai::ask(&custom("cat"), &dir, &prompt, &Cancel::new()).unwrap();
    assert_eq!(out, "가".repeat(200_000), "code fence removed, text intact");
    // Runs in the app's own scratch folder, never in the repository, so tool
    // hooks can't leave files in the working tree.
    let pwd = ai::ask(&custom("pwd"), &dir, "", &Cancel::new()).unwrap();
    assert_eq!(Path::new(&pwd).canonicalize().unwrap(), ai::scratch_dir().canonicalize().unwrap());
    ai::ask(&custom("touch hook-left-this; echo ok"), &dir, "", &Cancel::new()).unwrap();
    assert!(!dir.join("hook-left-this").exists());
    let _ = std::fs::remove_file(ai::scratch_dir().join("hook-left-this"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn failures_timeouts_and_cancel() {
    let dir = temp_repo("fail");
    let err = ai::ask(&custom("echo nope >&2; exit 3"), &dir, "", &Cancel::new()).unwrap_err().to_string();
    assert!(err.contains("nope") && err.contains('3'), "{err}");
    assert!(ai::ask(&custom("true"), &dir, "", &Cancel::new()).unwrap_err().to_string().contains("빈 답"));
    assert!(ai::ask(&custom("  "), &dir, "", &Cancel::new()).is_err());

    let start = Instant::now();
    let err = ai::ask_with_timeout(&custom("sleep 30"), &dir, "", &Cancel::new(), Duration::from_millis(300)).unwrap_err();
    assert!(err.to_string().contains("멈췄습니다"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(10));

    let cancel = Cancel::new();
    let c2 = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c2.cancel();
    });
    let start = Instant::now();
    let err = ai::ask(&custom("sleep 30"), &dir, "", &cancel).unwrap_err();
    assert!(err.to_string().contains("취소"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn git_reads_for_prompts() {
    let dir = temp_repo("reads");
    assert_eq!(ai::staged_diff(&dir).unwrap(), "");
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    std::fs::write(dir.join("b.txt"), "bee\n").unwrap();
    std::fs::write(dir.join("new.txt"), "new\n").unwrap();
    sh(&dir, &["add", "b.txt"]);

    let staged = ai::staged_diff(&dir).unwrap();
    assert!(staged.contains("+bee") && !staged.contains("a.txt"));
    let all = ai::all_changes_diff(&dir).unwrap();
    assert!(all.contains("+two") && all.contains("+bee") && all.contains("new.txt"));

    sh(&dir, &["commit", "-qm", "fix: b 추가\n\n본문"]);
    let msgs = ai::recent_messages(&dir, 15);
    assert_eq!(msgs, vec!["fix: b 추가\n\n본문".to_string(), "feat: 첫 커밋".to_string()]);
    let show = ai::commit_diff(&dir, "HEAD").unwrap();
    assert!(show.contains("fix: b 추가") && show.contains("+bee") && show.contains("b.txt |"));
    assert!(ai::repo_state(&dir).contains("On branch main"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_repository_without_commits() {
    let dir = std::env::temp_dir().join(format!("gitnamoo-ai-test-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    sh(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("x.txt"), "x\n").unwrap();
    sh(&dir, &["add", "x.txt"]);
    assert!(ai::recent_messages(&dir, 15).is_empty());
    assert!(ai::staged_diff(&dir).unwrap().contains("+x"));
    assert!(ai::all_changes_diff(&dir).unwrap().contains("+x"));
    let _ = std::fs::remove_dir_all(&dir);
}
