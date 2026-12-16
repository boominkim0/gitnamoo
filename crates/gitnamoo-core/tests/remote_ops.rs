//! Remotes, pushing (normal and --force-with-lease), progress, cancel and stall
//! detection against real repositories with a local bare "remote".

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gitnamoo_core::progress::{self, Progress, Watch};
use gitnamoo_core::remote::{self, PullMode, PushTarget};
use gitnamoo_core::{cli, guide};

fn sh(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gitnamoo-remote-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// (work repo, bare remote) with one commit on `main`, no remote configured yet.
fn setup(name: &str) -> (PathBuf, PathBuf) {
    let root = temp_dir(name);
    let bare = root.join("remote.git");
    std::fs::create_dir_all(&bare).unwrap();
    sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let work = root.join("work");
    std::fs::create_dir_all(&work).unwrap();
    sh(&work, &["init", "-q", "-b", "main"]);
    sh(&work, &["config", "user.name", "T"]);
    sh(&work, &["config", "user.email", "t@example.com"]);
    std::fs::write(work.join("a.txt"), "one\n").unwrap();
    sh(&work, &["add", "-A"]);
    sh(&work, &["commit", "-qm", "init"]);
    (work, bare)
}

fn commit(dir: &Path, text: &str) {
    std::fs::write(dir.join("a.txt"), text).unwrap();
    sh(dir, &["commit", "-qam", text]);
}

#[test]
fn manage_remotes_and_choose_push_target() {
    let (work, bare) = setup("manage");
    let url = bare.to_string_lossy().to_string();
    assert_eq!(remote::push_target(&work, "main").unwrap(), PushTarget::None);
    assert!(remote::default_remote(&work, "main").is_err());

    remote::add(&work, "upstream", &url).unwrap();
    assert_eq!(remote::push_target(&work, "main").unwrap(), PushTarget::Remote("upstream".into()));
    assert!(remote::add(&work, " ", &url).is_err());

    remote::add(&work, "mirror", &url).unwrap();
    assert_eq!(remote::push_target(&work, "main").unwrap(), PushTarget::Choose(vec!["mirror".into(), "upstream".into()]).sorted_eq());
    assert_eq!(remote::default_remote(&work, "main").unwrap(), "mirror", "no origin: the first remote");

    remote::rename(&work, "mirror", "origin").unwrap();
    assert_eq!(remote::default_remote(&work, "main").unwrap(), "origin");
    let list = remote::list(&work).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|r| r.url == url));

    // cli::push_branch is no longer tied to `origin`: it follows the upstream.
    remote::remove(&work, "origin").unwrap();
    cli::push_branch(&work, "main").unwrap();
    assert_eq!(sh(&work, &["config", "branch.main.remote"]), "upstream");
    remote::add(&work, "origin", &url).unwrap();
    assert_eq!(remote::push_target(&work, "main").unwrap(), PushTarget::Remote("upstream".into()));
    let _ = std::fs::remove_dir_all(work.parent().unwrap());
}

/// Order-insensitive comparison helper for `Choose` (git lists remotes sorted).
trait SortedEq {
    fn sorted_eq(self) -> Self;
}
impl SortedEq for PushTarget {
    fn sorted_eq(self) -> Self {
        match self {
            PushTarget::Choose(mut v) => {
                v.sort();
                PushTarget::Choose(v)
            }
            t => t,
        }
    }
}

#[test]
fn push_with_progress_force_with_lease_and_delete() {
    let (work, bare) = setup("push");
    remote::add(&work, "origin", &bare.to_string_lossy()).unwrap();
    let seen: Arc<Mutex<Vec<Progress>>> = Arc::default();
    let s = seen.clone();
    let watch = Watch {
        cancel: Arc::default(),
        idle: progress::DEFAULT_IDLE,
        on_progress: Box::new(move |p| s.lock().unwrap().push(p)),
    };
    remote::push_branch(&work, "main", "origin", false, &watch).unwrap();
    assert_eq!(sh(&work, &["rev-parse", "main"]), sh(&bare, &["rev-parse", "main"]));
    assert_eq!(sh(&work, &["rev-parse", "--abbrev-ref", "main@{upstream}"]), "origin/main");
    assert!(seen.lock().unwrap().iter().all(|p| p.percent <= 100));

    // Rewrite history: a normal push is rejected, the guide offers a safe force push.
    commit(&work, "two\n");
    remote::push_current(&work, &Watch::quiet()).unwrap();
    sh(&work, &["reset", "-q", "--hard", "HEAD~1"]);
    commit(&work, "rewritten\n");
    let err = remote::push_current(&work, &Watch::quiet()).unwrap_err();
    let g = guide::explain("올리기", &format!("{err:#}"));
    assert!(g.fixes.contains(&guide::Fix::ForcePush), "{err:#}");
    remote::push_branch(&work, "main", "origin", true, &Watch::quiet()).unwrap();
    assert_eq!(sh(&work, &["rev-parse", "main"]), sh(&bare, &["rev-parse", "main"]));

    // Someone else pushes: --force-with-lease refuses to overwrite it.
    let other = work.parent().unwrap().join("other");
    sh(work.parent().unwrap(), &["clone", "-q", &bare.to_string_lossy(), &other.to_string_lossy()]);
    sh(&other, &["config", "user.name", "O"]);
    sh(&other, &["config", "user.email", "o@example.com"]);
    commit(&other, "theirs\n");
    sh(&other, &["push", "-q"]);
    commit(&work, "mine\n");
    let err = remote::push_branch(&work, "main", "origin", true, &Watch::quiet()).unwrap_err();
    assert!(format!("{err:#}").contains("stale info"), "{err:#}");

    // Fetch / pull with progress, then delete a remote branch.
    remote::fetch_all(&work, &Watch::quiet()).unwrap();
    sh(&work, &["reset", "-q", "--hard", "origin/main"]);
    remote::pull(&work, PullMode::FastForward, &Watch::quiet()).unwrap();
    sh(&work, &["branch", "feat/x"]);
    remote::push_branch(&work, "feat/x", "origin", false, &Watch::quiet()).unwrap();
    assert!(sh(&bare, &["branch", "--list", "feat/x"]).contains("feat/x"));
    remote::delete_remote_branch(&work, "origin/feat/x", &Watch::quiet()).unwrap();
    assert!(sh(&bare, &["branch", "--list", "feat/x"]).is_empty());
    let _ = std::fs::remove_dir_all(work.parent().unwrap());
}

#[test]
fn push_to_differently_named_upstream() {
    let (work, bare) = setup("upstream-name");
    remote::add(&work, "origin", &bare.to_string_lossy()).unwrap();
    sh(&work, &["push", "-q", "origin", "main:feature-remote"]);
    sh(&work, &["branch", "-q", "--set-upstream-to=origin/feature-remote", "main"]);
    commit(&work, "two\n");
    remote::push_branch(&work, "main", "origin", false, &Watch::quiet()).unwrap();
    assert_eq!(sh(&bare, &["rev-parse", "feature-remote"]), sh(&work, &["rev-parse", "main"]));
    assert!(sh(&bare, &["branch", "--list", "main"]).is_empty(), "must not create a new remote branch");
    let _ = std::fs::remove_dir_all(work.parent().unwrap());
}

/// A remote that never answers: `ext::` runs `sleep`.
#[cfg(unix)]
fn hanging_repo(name: &str) -> PathBuf {
    let (work, _) = setup(name);
    sh(&work, &["config", "protocol.ext.allow", "always"]);
    sh(&work, &["remote", "add", "slow", "ext::sh -c sleep% 30"]);
    work
}

#[cfg(unix)]
#[test]
fn stalls_and_cancels() {
    let work = hanging_repo("stall");
    let watch = Watch { cancel: Arc::default(), idle: Duration::from_millis(400), on_progress: Box::new(|_| {}) };
    let t = Instant::now();
    let err = remote::fetch_all(&work, &watch).unwrap_err();
    assert!(format!("{err:#}").contains(progress::STALLED), "{err:#}");
    assert!(t.elapsed() < Duration::from_secs(10));
    assert_eq!(guide::explain("최신화", &format!("{err:#}")).fixes, vec![guide::Fix::Retry]);

    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c.store(true, Ordering::Relaxed);
    });
    let watch = Watch { cancel, idle: progress::DEFAULT_IDLE, on_progress: Box::new(|_| {}) };
    let t = Instant::now();
    let err = remote::fetch_all(&work, &watch).unwrap_err();
    assert!(progress::is_cancelled(&err), "{err:#}");
    assert!(t.elapsed() < Duration::from_secs(10));
    let _ = std::fs::remove_dir_all(work.parent().unwrap());
}
