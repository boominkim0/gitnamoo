//! Remotes, pushing to the right one, network operations with progress, and
//! the GitHub CLI (`gh`) for pull requests.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use anyhow::{Result, bail};

use crate::progress::{self, Watch};

fn run(workdir: &Path, args: &[&str]) -> Result<String> {
    let out = crate::cli::git(workdir).args(args).output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    /// Fetch URL.
    pub url: String,
}

impl Remote {
    pub fn is_github(&self) -> bool {
        is_github(&self.url)
    }
}

/// `https://github.com/a/b`, `git@github.com:a/b.git`, `ssh://git@github.com/a/b`.
pub fn is_github(url: &str) -> bool {
    let u = url.to_lowercase();
    u.contains("github.com/") || u.contains("github.com:")
}

/// Remotes in configuration order.
pub fn list(workdir: &Path) -> Result<Vec<Remote>> {
    Ok(parse_remote_v(&run(workdir, &["remote", "-v"])?))
}

fn parse_remote_v(text: &str) -> Vec<Remote> {
    let mut remotes = Vec::new();
    for line in text.lines() {
        let mut f = line.split_whitespace();
        if let (Some(name), Some(url), Some("(fetch)")) = (f.next(), f.next(), f.next()) {
            remotes.push(Remote { name: name.to_string(), url: url.to_string() });
        }
    }
    remotes
}

pub fn add(workdir: &Path, name: &str, url: &str) -> Result<()> {
    if name.trim().is_empty() || url.trim().is_empty() {
        bail!("원격 이름과 주소를 모두 입력해주세요");
    }
    run(workdir, &["remote", "add", name.trim(), url.trim()]).map(|_| ())
}

pub fn remove(workdir: &Path, name: &str) -> Result<()> {
    run(workdir, &["remote", "remove", name]).map(|_| ())
}

pub fn rename(workdir: &Path, old: &str, new: &str) -> Result<()> {
    run(workdir, &["remote", "rename", old, new.trim()]).map(|_| ())
}

pub fn set_url(workdir: &Path, name: &str, url: &str) -> Result<()> {
    run(workdir, &["remote", "set-url", name, url.trim()]).map(|_| ())
}

fn config(workdir: &Path, key: &str) -> Option<String> {
    run(workdir, &["config", "--get", key]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Where a branch should be pushed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushTarget {
    /// The upstream's remote, or the only remote.
    Remote(String),
    /// No upstream and several remotes: the user picks one.
    Choose(Vec<String>),
    /// The repository has no remote at all.
    None,
}

/// Upstream remote of `branch`, else the only remote, else ask.
pub fn push_target(workdir: &Path, branch: &str) -> Result<PushTarget> {
    if let Some(r) = config(workdir, &format!("branch.{branch}.remote")).filter(|r| r != ".") {
        return Ok(PushTarget::Remote(r));
    }
    let names: Vec<String> = list(workdir)?.into_iter().map(|r| r.name).collect();
    Ok(match names.len() {
        0 => PushTarget::None,
        1 => PushTarget::Remote(names[0].clone()),
        _ => PushTarget::Choose(names),
    })
}

/// Like [`push_target`] but without asking: when several remotes exist and
/// none is the upstream, `origin` (if present) or the first one.
pub fn default_remote(workdir: &Path, branch: &str) -> Result<String> {
    match push_target(workdir, branch)? {
        PushTarget::Remote(r) => Ok(r),
        PushTarget::Choose(names) => {
            Ok(names.iter().find(|n| *n == "origin").cloned().unwrap_or_else(|| names[0].clone()))
        }
        PushTarget::None => bail!("원격 저장소가 없습니다. 사이드바의 '원격 저장소'에서 원격을 추가해 주세요."),
    }
}

/// Arguments for pushing `branch` to `remote`. With an upstream on that
/// remote, pushes to the upstream branch (its name may differ); otherwise
/// creates the remote branch and sets it as upstream. `force` uses
/// `--force-with-lease`, which refuses if the remote moved since the last fetch.
pub fn push_args(workdir: &Path, branch: &str, remote: &str, force: bool) -> Vec<String> {
    let upstream_remote = config(workdir, &format!("branch.{branch}.remote"));
    let merge = config(workdir, &format!("branch.{branch}.merge"));
    let mut args = vec!["push".to_string()];
    if force {
        args.push("--force-with-lease".into());
    }
    match merge.filter(|_| upstream_remote.as_deref() == Some(remote)) {
        Some(m) => {
            args.push(remote.into());
            args.push(format!("refs/heads/{branch}:{m}"));
        }
        None => {
            args.push("-u".into());
            args.push(remote.into());
            args.push(format!("refs/heads/{branch}:refs/heads/{branch}"));
        }
    }
    args
}

fn run_args(workdir: &Path, mut args: Vec<String>, watch: &Watch) -> Result<()> {
    args.insert(1, "--progress".into());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    progress::run(workdir, &args, watch)
}

pub fn fetch_all(workdir: &Path, watch: &Watch) -> Result<()> {
    progress::run(workdir, &["fetch", "--progress", "--all", "--prune"], watch)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullMode {
    FastForward,
    Rebase,
    Merge,
}

pub fn pull(workdir: &Path, mode: PullMode, watch: &Watch) -> Result<()> {
    let how: &[&str] = match mode {
        PullMode::FastForward => &["--ff-only"],
        PullMode::Rebase => &["--rebase"],
        PullMode::Merge => &["--no-rebase", "--no-edit"],
    };
    let mut args = vec!["pull", "--progress"];
    args.extend_from_slice(how);
    progress::run(workdir, &args, watch)
}

/// `git push` of the current branch with git's own defaults.
pub fn push_current(workdir: &Path, watch: &Watch) -> Result<()> {
    progress::run(workdir, &["push", "--progress"], watch)
}

pub fn push_branch(workdir: &Path, branch: &str, remote: &str, force: bool, watch: &Watch) -> Result<()> {
    run_args(workdir, push_args(workdir, branch, remote, force), watch)
}

/// `origin/feature/x` → delete `feature/x` on `origin`. Remote names may
/// contain `/`, so the longest matching remote name wins.
pub fn delete_remote_branch(workdir: &Path, remote_branch: &str, watch: &Watch) -> Result<()> {
    let names: Vec<String> = list(workdir)?.into_iter().map(|r| r.name).collect();
    let Some((remote, branch)) = split_remote_branch(&names, remote_branch) else {
        bail!("원격 브랜치 이름이 아닙니다: {remote_branch}")
    };
    progress::run(workdir, &["push", "--progress", &remote, "--delete", &branch], watch)
}

fn split_remote_branch(remotes: &[String], full: &str) -> Option<(String, String)> {
    remotes
        .iter()
        .filter(|r| full.len() > r.len() + 1 && full.starts_with(r.as_str()) && full.as_bytes()[r.len()] == b'/')
        .max_by_key(|r| r.len())
        .map(|r| (r.clone(), full[r.len() + 1..].to_string()))
        .or_else(|| full.split_once('/').map(|(r, b)| (r.to_string(), b.to_string())))
}

// ------------------------------------------------------------- GitHub (gh)

/// Path of the `gh` program, if installed. Apps started from the Dock get a
/// short PATH, so the usual install folders are checked too.
pub fn gh_program() -> Option<PathBuf> {
    static GH: OnceLock<Option<PathBuf>> = OnceLock::new();
    GH.get_or_init(|| {
        let exe = if cfg!(windows) { "gh.exe" } else { "gh" };
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        if cfg!(windows) {
            dirs.push(PathBuf::from(r"C:\Program Files\GitHub CLI"));
        } else {
            dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
        }
        dirs.into_iter().map(|d| d.join(exe)).find(|p| p.is_file())
    })
    .clone()
}

fn gh(workdir: &Path, args: &[&str]) -> Result<String> {
    let Some(program) = gh_program() else { bail!("GitHub CLI(gh)를 찾지 못했습니다") };
    let mut c = Command::new(program);
    crate::cli::no_window(&mut c);
    let out = c
        .current_dir(workdir)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        bail!("gh {} 실패: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Open pull requests: head branch name → PR number.
pub fn pr_list(workdir: &Path) -> Result<HashMap<String, u32>> {
    let out = gh(
        workdir,
        &["pr", "list", "--state", "open", "--limit", "200", "--json", "number,headRefName", "--jq", r#".[] | "\(.number) \(.headRefName)""#],
    )?;
    Ok(parse_pr_lines(&out))
}

fn parse_pr_lines(text: &str) -> HashMap<String, u32> {
    text.lines()
        .filter_map(|l| {
            let (n, branch) = l.trim().split_once(' ')?;
            Some((branch.to_string(), n.parse().ok()?))
        })
        .collect()
}

/// Open the browser's "new pull request" page for `branch`.
pub fn pr_create_web(workdir: &Path, branch: &str) -> Result<()> {
    gh(workdir, &["pr", "create", "--web", "--head", branch]).map(|_| ())
}

/// Open the pull request of `branch` in the browser.
pub fn pr_view_web(workdir: &Path, branch: &str) -> Result<()> {
    gh(workdir, &["pr", "view", branch, "--web"]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remotes() {
        let r = parse_remote_v("origin\tgit@github.com:a/b.git (fetch)\norigin\tgit@github.com:a/b.git (push)\nup\thttps://example.com/x (fetch)\n");
        assert_eq!(r.len(), 2);
        assert!(r[0].is_github());
        assert!(!r[1].is_github());
        assert!(is_github("https://GitHub.com/a/b"));
    }

    #[test]
    fn splits_remote_branch() {
        let remotes = vec!["origin".to_string(), "team/x".to_string()];
        assert_eq!(split_remote_branch(&remotes, "origin/feat/a"), Some(("origin".into(), "feat/a".into())));
        assert_eq!(split_remote_branch(&remotes, "team/x/main"), Some(("team/x".into(), "main".into())));
        assert_eq!(split_remote_branch(&remotes, "other/main"), Some(("other".into(), "main".into())));
    }

    #[test]
    fn parses_pr_lines() {
        let m = parse_pr_lines("12 feat/login\n7 main\nbad\n");
        assert_eq!(m.get("feat/login"), Some(&12));
        assert_eq!(m.get("main"), Some(&7));
        assert_eq!(m.len(), 2);
    }
}
