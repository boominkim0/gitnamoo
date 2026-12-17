//! Operations delegated to the system `git` binary.
//!
//! Like Fork, writes (switch, fetch, pull, push, commit…) go through real git
//! so hooks, credentials and config behave exactly as on the command line.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};
use gix::ObjectId;

/// Keep a console window from flashing up for each `git` run on Windows.
pub fn no_window(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

pub(crate) fn git(workdir: &Path) -> Command {
    let mut c = Command::new("git");
    no_window(&mut c);
    crate::askpass::apply(&mut c);
    c.current_dir(workdir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .arg("-c")
        .arg("core.quotepath=false")
        .stdin(Stdio::null());
    c
}

fn run(workdir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git(workdir).args(args).output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), err.trim());
    }
    Ok(out.stdout)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
    Untracked,
}

impl ChangeKind {
    fn from_letter(c: u8) -> Self {
        match c {
            b'A' => Self::Added,
            b'D' => Self::Deleted,
            b'R' => Self::Renamed,
            b'C' => Self::Copied,
            b'T' => Self::TypeChanged,
            b'U' => Self::Unmerged,
            b'?' => Self::Untracked,
            _ => Self::Modified,
        }
    }
    pub fn letter(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Copied => "C",
            Self::TypeChanged => "T",
            Self::Unmerged => "U",
            Self::Untracked => "?",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub kind: ChangeKind,
    pub path: String,
    pub old_path: Option<String>,
}

/// Files changed by `commit` relative to its first parent (or the empty tree).
pub fn commit_files(workdir: &Path, commit: ObjectId, first_parent: Option<ObjectId>) -> Result<Vec<FileChange>> {
    let c = commit.to_string();
    let p;
    let mut args = vec!["diff-tree", "-r", "-z", "-M", "--name-status", "--no-commit-id"];
    match first_parent {
        Some(parent) => {
            p = parent.to_string();
            args.push(&p);
            args.push(&c);
        }
        None => {
            args.push("--root");
            args.push(&c);
        }
    }
    let out = run(workdir, &args)?;
    Ok(parse_name_status(&out))
}

fn parse_name_status(out: &[u8]) -> Vec<FileChange> {
    let mut fields = out.split(|b| *b == 0).filter(|f| !f.is_empty());
    let mut files = Vec::new();
    while let Some(status) = fields.next() {
        let kind = ChangeKind::from_letter(status[0]);
        let first = fields.next().map(|f| String::from_utf8_lossy(f).into_owned()).unwrap_or_default();
        if matches!(kind, ChangeKind::Renamed | ChangeKind::Copied) {
            let second = fields.next().map(|f| String::from_utf8_lossy(f).into_owned()).unwrap_or_default();
            files.push(FileChange { kind, path: second, old_path: Some(first) });
        } else {
            files.push(FileChange { kind, path: first, old_path: None });
        }
    }
    files
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Header,
    Hunk,
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: Box<str>,
}

/// Lines beyond this are dropped so a huge generated file cannot balloon memory.
pub const MAX_DIFF_LINES: usize = 20_000;

#[derive(Clone, Debug, Default)]
pub struct FileDiff {
    pub lines: Vec<DiffLine>,
    pub truncated: bool,
    pub binary: bool,
}

/// Patch of one file in `commit` against its first parent.
pub fn commit_file_diff(
    workdir: &Path,
    commit: ObjectId,
    first_parent: Option<ObjectId>,
    file: &FileChange,
) -> Result<FileDiff> {
    let c = commit.to_string();
    let base = first_parent.map(|p| p.to_string());
    let mut args: Vec<&str> = vec!["diff", "--no-color", "--no-ext-diff", "-M", "--unified=3"];
    match &base {
        Some(b) => args.push(b),
        // Empty tree: diff against nothing for a root commit.
        None => args.push("4b825dc642cb6eb9a060e54bf8d69288fbee4904"),
    }
    args.push(&c);
    args.push("--");
    if let Some(old) = &file.old_path {
        args.push(old);
    }
    args.push(&file.path);
    let out = run(workdir, &args)?;
    Ok(parse_patch(&out))
}

pub fn parse_patch(out: &[u8]) -> FileDiff {
    let text = String::from_utf8_lossy(out);
    let mut diff = FileDiff::default();
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in text.lines() {
        if diff.lines.len() >= MAX_DIFF_LINES {
            diff.truncated = true;
            break;
        }
        if line.starts_with("Binary files ") {
            diff.binary = true;
        }
        let (kind, o, n) = if line.starts_with("@@") {
            in_hunk = true;
            let (o, n) = parse_hunk_header(line);
            old_no = o;
            new_no = n;
            (LineKind::Hunk, None, None)
        } else if !in_hunk {
            // Skip the `diff --git`/index/---/+++ preamble; only keep notable lines.
            if line.starts_with("diff --git") || line.starts_with("index ") || line.starts_with("--- ") || line.starts_with("+++ ") {
                continue;
            }
            (LineKind::Header, None, None)
        } else if let Some(rest) = line.strip_prefix('+') {
            let _ = rest;
            new_no += 1;
            (LineKind::Added, None, Some(new_no))
        } else if line.starts_with('-') {
            old_no += 1;
            (LineKind::Removed, Some(old_no), None)
        } else if line.starts_with('\\') {
            (LineKind::Header, None, None)
        } else if line.starts_with("diff --git") {
            in_hunk = false;
            continue;
        } else {
            old_no += 1;
            new_no += 1;
            (LineKind::Context, Some(old_no), Some(new_no))
        };
        let body = match kind {
            LineKind::Added | LineKind::Removed | LineKind::Context => line.get(1..).unwrap_or(""),
            _ => line,
        };
        diff.lines.push(DiffLine { kind, old_no: o, new_no: n, text: body.replace('\t', "    ").into() });
    }
    diff
}

/// `@@ -a,b +c,d @@` → (a-1, c-1) so the first line increments to a / c.
fn parse_hunk_header(line: &str) -> (u32, u32) {
    let mut parts = line.split_whitespace().skip(1);
    let num = |s: Option<&str>| -> u32 {
        s.and_then(|s| s[1..].split(',').next()).and_then(|n| n.parse().ok()).unwrap_or(1)
    };
    let o = num(parts.next());
    let n = num(parts.next());
    (o.saturating_sub(1), n.saturating_sub(1))
}

/// Number of changed entries in the working tree and index (for the sidebar badge).
pub fn status_count(workdir: &Path) -> Result<usize> {
    let out = run(workdir, &["status", "--porcelain=v1", "-z", "--untracked-files=normal"])?;
    Ok(out.split(|b| *b == 0).filter(|e| e.len() > 3).count())
}

pub fn switch_branch(workdir: &Path, branch: &str) -> Result<()> {
    run(workdir, &["switch", branch]).map(|_| ())
}

/// Create a local tracking branch for `origin/foo` and switch to it.
pub fn switch_remote_branch(workdir: &Path, remote_branch: &str) -> Result<()> {
    run(workdir, &["switch", "--track", remote_branch]).map(|_| ())
}

pub fn fetch_all(workdir: &Path) -> Result<()> {
    run(workdir, &["fetch", "--all", "--prune"]).map(|_| ())
}

pub fn pull(workdir: &Path) -> Result<()> {
    run(workdir, &["pull", "--ff-only"]).map(|_| ())
}

/// Stash tracked and untracked changes.
pub fn stash(workdir: &Path) -> Result<()> {
    let out = run(workdir, &["stash", "push", "--include-untracked"])?;
    if String::from_utf8_lossy(&out).contains("No local changes") {
        bail!("임시저장할 변경 사항이 없습니다");
    }
    Ok(())
}

/// Commits (ahead, behind) relative to the upstream branch, if one is set.
pub fn ahead_behind(workdir: &Path) -> Option<(u32, u32)> {
    let out = run(workdir, &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]).ok()?;
    let s = String::from_utf8_lossy(&out);
    let mut it = s.split_whitespace().filter_map(|n| n.parse().ok());
    Some((it.next()?, it.next()?))
}

pub fn pull_rebase(workdir: &Path) -> Result<()> {
    run(workdir, &["pull", "--rebase"]).map(|_| ())
}

pub fn pull_merge(workdir: &Path) -> Result<()> {
    run(workdir, &["pull", "--no-rebase", "--no-edit"]).map(|_| ())
}

/// Stash local changes, fast-forward pull, then put the changes back.
/// If the pull fails the changes are restored before returning the error.
pub fn stash_and_pull(workdir: &Path) -> Result<()> {
    stash(workdir)?;
    let pulled = pull(workdir);
    let restored = run(workdir, &["stash", "pop"]).map(|_| ());
    pulled?;
    restored.map_err(|e| anyhow::anyhow!("받기는 완료했지만 임시저장을 다시 적용하다 충돌이 났습니다. 작업사항에서 정리해 주세요.\n{e:#}"))
}

/// Push the current branch to origin and remember it as upstream.
pub fn push_set_upstream(workdir: &Path) -> Result<()> {
    let out = run(workdir, &["branch", "--show-current"])?;
    let branch = String::from_utf8_lossy(&out).trim().to_string();
    if branch.is_empty() {
        bail!("You are not currently on a branch");
    }
    push_branch(workdir, &branch)
}

pub fn merge_abort(workdir: &Path) -> Result<()> {
    run(workdir, &["merge", "--abort"]).map(|_| ())
}

pub fn rebase_abort(workdir: &Path) -> Result<()> {
    run(workdir, &["rebase", "--abort"]).map(|_| ())
}

/// Remove a stale `.git/index.lock` left by a crashed git process.
pub fn remove_index_lock(workdir: &Path) -> Result<()> {
    let out = run(workdir, &["rev-parse", "--git-dir"])?;
    let git_dir = workdir.join(String::from_utf8_lossy(&out).trim());
    let lock = git_dir.join("index.lock");
    if lock.exists() {
        std::fs::remove_file(&lock)?;
    }
    Ok(())
}

pub fn push(workdir: &Path) -> Result<()> {
    run(workdir, &["push"]).map(|_| ())
}


// ------------------------------------------------------------- working tree

#[derive(Clone, Debug)]
pub struct StatusEntry {
    pub path: String,
    pub old_path: Option<String>,
    /// Change recorded in the index (staged).
    pub staged: Option<ChangeKind>,
    /// Change in the working tree not yet staged (includes untracked).
    pub unstaged: Option<ChangeKind>,
}

pub fn status(workdir: &Path) -> Result<Vec<StatusEntry>> {
    let out = run(workdir, &["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    Ok(parse_status(&out))
}

fn parse_status(out: &[u8]) -> Vec<StatusEntry> {
    let mut fields = out.split(|b| *b == 0).filter(|f| f.len() >= 3);
    let mut entries = Vec::new();
    while let Some(f) = fields.next() {
        let (x, y) = (f[0], f[1]);
        let path = String::from_utf8_lossy(&f[3..]).into_owned();
        let old_path = if x == b'R' || x == b'C' {
            fields.next().map(|o| String::from_utf8_lossy(o).into_owned())
        } else {
            None
        };
        let (staged, unstaged) = if x == b'?' {
            (None, Some(ChangeKind::Untracked))
        } else if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
            (None, Some(ChangeKind::Unmerged))
        } else {
            let k = |c: u8| (c != b' ').then(|| ChangeKind::from_letter(c));
            (k(x), k(y))
        };
        entries.push(StatusEntry { path, old_path, staged, unstaged });
    }
    entries
}

/// Diff of one working-tree file: staged (index vs HEAD) or unstaged (worktree vs index).
pub fn working_diff(workdir: &Path, path: &str, staged: bool, untracked: bool) -> Result<FileDiff> {
    if untracked {
        // `--no-index` exits 1 when files differ, so don't treat that as failure.
        let out = git(workdir)
            .args(["diff", "--no-color", "--no-ext-diff", "--no-index", "--", "/dev/null", path])
            .output()?;
        return Ok(parse_patch(&out.stdout));
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-M"];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", path]);
    Ok(parse_patch(&run(workdir, &args)?))
}

pub fn stage(workdir: &Path, paths: &[String]) -> Result<()> {
    let mut args = vec!["add", "-A", "--"];
    args.extend(paths.iter().map(String::as_str));
    run(workdir, &args).map(|_| ())
}

pub fn unstage(workdir: &Path, paths: &[String]) -> Result<()> {
    let mut args = vec!["restore", "--staged", "--"];
    args.extend(paths.iter().map(String::as_str));
    if run(workdir, &args).is_ok() {
        return Ok(());
    }
    // No HEAD yet (fresh repository): drop from the index instead.
    let mut args = vec!["rm", "--cached", "-r", "-q", "--"];
    args.extend(paths.iter().map(String::as_str));
    run(workdir, &args).map(|_| ())
}

/// Throw away the unstaged changes under `paths`: tracked files go back to their
/// staged (or committed) content, untracked files and folders are deleted.
/// Ignored files are left alone.
pub fn discard(workdir: &Path, paths: &[String]) -> Result<()> {
    // `restore` fails on a path it doesn't track, so give it only the tracked ones
    // (a folder counts when anything in it is tracked).
    let tracked: Vec<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|p| run(workdir, &["ls-files", "-z", "--", p]).is_ok_and(|out| !out.is_empty()))
        .collect();
    if !tracked.is_empty() {
        let mut args = vec!["restore", "--worktree", "--"];
        args.extend(tracked);
        run(workdir, &args)?;
    }
    let mut args = vec!["clean", "-f", "-d", "-q", "--"];
    args.extend(paths.iter().map(String::as_str));
    run(workdir, &args).map(|_| ())
}

pub fn stage_all(workdir: &Path) -> Result<()> {
    run(workdir, &["add", "-A"]).map(|_| ())
}

pub fn unstage_all(workdir: &Path) -> Result<()> {
    run(workdir, &["reset", "-q"]).map(|_| ())
}

pub fn commit(workdir: &Path, message: &str) -> Result<()> {
    if message.trim().is_empty() {
        bail!("커밋 메시지를 입력해주세요");
    }
    run(workdir, &["commit", "-q", "-m", message]).map(|_| ())
}


// ----------------------------------------------------------------- branches

pub fn create_branch(workdir: &Path, name: &str, start: &str, checkout: bool) -> Result<()> {
    if checkout {
        run(workdir, &["switch", "-c", name, start]).map(|_| ())
    } else {
        run(workdir, &["branch", name, start]).map(|_| ())
    }
}

pub fn rename_branch(workdir: &Path, old: &str, new: &str) -> Result<()> {
    run(workdir, &["branch", "-m", old, new]).map(|_| ())
}

/// Delete a local branch. Without `force`, git refuses unmerged branches.
pub fn delete_branch(workdir: &Path, name: &str, force: bool) -> Result<()> {
    run(workdir, &["branch", if force { "-D" } else { "-d" }, name]).map(|_| ())
}

/// `origin/feature/x` → delete `feature/x` on `origin`.
pub fn delete_remote_branch(workdir: &Path, remote_branch: &str) -> Result<()> {
    let Some((remote, branch)) = remote_branch.split_once('/') else { bail!("원격 브랜치 이름이 아닙니다: {remote_branch}") };
    run(workdir, &["push", remote, "--delete", branch]).map(|_| ())
}

pub fn merge(workdir: &Path, rev: &str) -> Result<()> {
    run(workdir, &["merge", "--no-edit", rev]).map(|_| ())
}

pub fn rebase(workdir: &Path, onto: &str) -> Result<()> {
    run(workdir, &["rebase", onto]).map(|_| ())
}

/// Push a local branch to its upstream remote (or the only remote, or
/// `origin`), setting upstream if missing.
pub fn push_branch(workdir: &Path, branch: &str) -> Result<()> {
    let remote = crate::remote::default_remote(workdir, branch)?;
    let args = crate::remote::push_args(workdir, branch, &remote, false);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run(workdir, &args).map(|_| ())
}

pub fn delete_tag(workdir: &Path, tag: &str) -> Result<()> {
    run(workdir, &["tag", "-d", tag]).map(|_| ())
}

pub fn checkout_detached(workdir: &Path, rev: &str) -> Result<()> {
    run(workdir, &["switch", "--detach", rev]).map(|_| ())
}


// ----------------------------------------------------------------- overview

/// Quick facts about a repository for the "open repository" screen.
#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub branch: Option<String>,
    /// (summary, author, unix time) of HEAD.
    pub last_commit: Option<(String, String, i64)>,
    /// (name, fetch url)
    pub remotes: Vec<(String, String)>,
    pub changes: usize,
}

pub fn overview(workdir: &Path) -> Overview {
    let text = |args: &[&str]| run(workdir, args).map(|o| String::from_utf8_lossy(&o).trim().to_string()).ok();
    let branch = text(&["branch", "--show-current"]).filter(|b| !b.is_empty());
    let last_commit = text(&["log", "-1", "--format=%s%x00%an%x00%ct"]).and_then(|l| {
        let mut f = l.split('\0');
        Some((f.next()?.to_string(), f.next()?.to_string(), f.next()?.parse().ok()?))
    });
    let mut remotes = Vec::new();
    for line in text(&["remote", "-v"]).unwrap_or_default().lines() {
        let mut f = line.split_whitespace();
        if let (Some(name), Some(url), Some("(fetch)")) = (f.next(), f.next(), f.next()) {
            remotes.push((name.to_string(), url.to_string()));
        }
    }
    let changes = status_count(workdir).unwrap_or(0);
    Overview { branch, last_commit, remotes, changes }
}


// ------------------------------------------------------------------ commits

/// Cherry-pick `revs` in the given order (pass oldest first).
pub fn cherry_pick(workdir: &Path, revs: &[String]) -> Result<()> {
    let mut args = vec!["cherry-pick"];
    args.extend(revs.iter().map(String::as_str));
    run(workdir, &args).map(|_| ())
}

/// Revert `revs` in the given order (pass newest first), one commit each.
pub fn revert(workdir: &Path, revs: &[String]) -> Result<()> {
    let mut args = vec!["revert", "--no-edit"];
    args.extend(revs.iter().map(String::as_str));
    run(workdir, &args).map(|_| ())
}

/// Stop an in-progress cherry-pick or revert and restore the previous state.
pub fn abort_sequencer(workdir: &Path) -> Result<()> {
    run(workdir, &["cherry-pick", "--abort"]).or_else(|_| run(workdir, &["revert", "--abort"])).map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    /// Keep changes in the working tree (`--mixed`).
    Mixed,
    /// Discard all changes (`--hard`).
    Hard,
}

pub fn reset(workdir: &Path, rev: &str, mode: ResetMode) -> Result<()> {
    let flag = match mode {
        ResetMode::Mixed => "--mixed",
        ResetMode::Hard => "--hard",
    };
    run(workdir, &["reset", "-q", flag, rev]).map(|_| ())
}

// -------------------------------------------------------------------- stash

#[derive(Clone, Debug)]
pub struct StashEntry {
    /// `stash@{n}`
    pub name: String,
    pub id: ObjectId,
    pub message: String,
    pub time: i64,
}

pub fn stashes(workdir: &Path) -> Result<Vec<StashEntry>> {
    let out = run(workdir, &["stash", "list", "--format=%gd%x00%H%x00%gs%x00%ct%x00"])?;
    let mut f = out.split(|b| *b == 0).map(|x| String::from_utf8_lossy(x).trim().to_string());
    let mut list = Vec::new();
    while let (Some(name), Some(id), Some(message), Some(time)) = (f.next(), f.next(), f.next(), f.next()) {
        let Ok(id) = ObjectId::from_hex(id.as_bytes()) else { break };
        list.push(StashEntry { name, id, message, time: time.parse().unwrap_or(0) });
    }
    Ok(list)
}

pub fn stash_apply(workdir: &Path, name: &str) -> Result<()> {
    run(workdir, &["stash", "apply", name]).map(|_| ())
}

pub fn stash_pop(workdir: &Path, name: &str) -> Result<()> {
    run(workdir, &["stash", "pop", name]).map(|_| ())
}

/// Rename a stash. Git has no rename, so the same stash commit is stored again
/// with the new message (it becomes `stash@{0}`), then the old entry — now one
/// position further down — is dropped. Storing first means a failure never
/// loses the stash.
pub fn stash_rename(workdir: &Path, entry: &StashEntry, message: &str) -> Result<()> {
    let Some(n) = entry.name.strip_prefix("stash@{").and_then(|r| r.strip_suffix('}')).and_then(|n| n.parse::<usize>().ok()) else {
        bail!("임시저장 이름을 알 수 없습니다: {}", entry.name)
    };
    let id = entry.id.to_string();
    run(workdir, &["stash", "store", "-m", message, &id])?;
    let old = format!("stash@{{{}}}", n + 1);
    // Make sure we drop the right entry.
    let check = run(workdir, &["rev-parse", &old])?;
    if String::from_utf8_lossy(&check).trim() != id {
        bail!("임시저장 목록이 바뀌어 이전 항목을 지우지 않았습니다");
    }
    run(workdir, &["stash", "drop", &old]).map(|_| ())
}

pub fn stash_drop(workdir: &Path, name: &str) -> Result<()> {
    run(workdir, &["stash", "drop", name]).map(|_| ())
}


// -------------------------------------------------------------- file views

/// Contents of `path` as staged in the index (`git show :path`).
pub fn file_in_index(workdir: &Path, path: &str) -> Result<Vec<u8>> {
    run(workdir, &["show", &format!(":{path}")])
}

/// Contents of `path` in the last commit (`git show HEAD:path`).
pub fn file_at_head(workdir: &Path, path: &str) -> Result<Vec<u8>> {
    run(workdir, &["show", &format!("HEAD:{path}")])
}

/// Contents of `path` at `rev` (`git show rev:path`).
pub fn file_at(workdir: &Path, rev: ObjectId, path: &str) -> Result<Vec<u8>> {
    run(workdir, &["show", &format!("{rev}:{path}")])
}

/// Working-tree `path` compared with its version in `commit`, as a diff with
/// the whole file as context (so every current line appears, either as
/// context — unchanged since the commit — or as an addition).
pub fn worktree_vs_commit(workdir: &Path, commit: ObjectId, path: &str) -> Result<FileDiff> {
    let c = commit.to_string();
    let out = run(workdir, &["diff", "--no-color", "--no-ext-diff", "--unified=100000000", &c, "--", path])?;
    Ok(parse_patch(&out))
}

/// One row of a side-by-side diff. `None` on a side means "no line here".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SplitRow {
    Hunk(Box<str>),
    Lines { left: Option<(u32, Box<str>, bool)>, right: Option<(u32, Box<str>, bool)> },
}

/// Pair a unified diff into rows for a two-column view: context lines appear on
/// both sides; a run of removals is matched line-by-line with the additions
/// that follow it (`bool` = changed).
pub fn split_rows(diff: &FileDiff) -> Vec<SplitRow> {
    let mut rows = Vec::new();
    let mut removed: Vec<(u32, Box<str>)> = Vec::new();
    let mut added: Vec<(u32, Box<str>)> = Vec::new();
    let flush = |rows: &mut Vec<SplitRow>, removed: &mut Vec<(u32, Box<str>)>, added: &mut Vec<(u32, Box<str>)>| {
        let n = removed.len().max(added.len());
        let mut r = removed.drain(..);
        let mut a = added.drain(..);
        for _ in 0..n {
            rows.push(SplitRow::Lines {
                left: r.next().map(|(n, t)| (n, t, true)),
                right: a.next().map(|(n, t)| (n, t, true)),
            });
        }
    };
    for l in &diff.lines {
        match l.kind {
            LineKind::Removed => {
                if !added.is_empty() {
                    flush(&mut rows, &mut removed, &mut added);
                }
                removed.push((l.old_no.unwrap_or(0), l.text.clone()));
            }
            LineKind::Added => added.push((l.new_no.unwrap_or(0), l.text.clone())),
            LineKind::Context => {
                flush(&mut rows, &mut removed, &mut added);
                rows.push(SplitRow::Lines {
                    left: Some((l.old_no.unwrap_or(0), l.text.clone(), false)),
                    right: Some((l.new_no.unwrap_or(0), l.text.clone(), false)),
                });
            }
            LineKind::Hunk | LineKind::Header => {
                flush(&mut rows, &mut removed, &mut added);
                rows.push(SplitRow::Hunk(l.text.clone()));
            }
        }
    }
    flush(&mut rows, &mut removed, &mut added);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status() {
        let f = parse_name_status(b"M\0a.rs\0R100\0old.rs\0new.rs\0A\0b c.rs\0");
        assert_eq!(f.len(), 3);
        assert_eq!(f[1].kind, ChangeKind::Renamed);
        assert_eq!(f[1].path, "new.rs");
        assert_eq!(f[1].old_path.as_deref(), Some("old.rs"));
        assert_eq!(f[2].path, "b c.rs");
    }

    #[test]
    fn status_parse() {
        let e = parse_status(b"M  a.rs\0 M b.rs\0?? new.txt\0R  to.rs\0from.rs\0MM both.rs\0UU c.rs\0");
        assert_eq!(e.len(), 6);
        assert_eq!((e[0].staged, e[0].unstaged), (Some(ChangeKind::Modified), None));
        assert_eq!((e[1].staged, e[1].unstaged), (None, Some(ChangeKind::Modified)));
        assert_eq!(e[2].unstaged, Some(ChangeKind::Untracked));
        assert_eq!(e[3].path, "to.rs");
        assert_eq!(e[3].old_path.as_deref(), Some("from.rs"));
        assert!(e[4].staged.is_some() && e[4].unstaged.is_some());
        assert_eq!(e[5].unstaged, Some(ChangeKind::Unmerged));
    }

    #[test]
    fn split_pairs_changes() {
        let d = parse_patch(b"@@ -1,3 +1,3 @@\n a\n-b\n-c\n+B\n d\n");
        let rows = split_rows(&d);
        assert!(matches!(rows[0], SplitRow::Hunk(_)));
        // `a` on both sides, then b|B, c|(none), then d.
        assert_eq!(rows[1], SplitRow::Lines { left: Some((1, "a".into(), false)), right: Some((1, "a".into(), false)) });
        assert_eq!(rows[2], SplitRow::Lines { left: Some((2, "b".into(), true)), right: Some((2, "B".into(), true)) });
        assert_eq!(rows[3], SplitRow::Lines { left: Some((3, "c".into(), true)), right: None });
        assert_eq!(rows[4], SplitRow::Lines { left: Some((4, "d".into(), false)), right: Some((3, "d".into(), false)) });
    }

    #[test]
    fn patch() {
        let p = b"diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -3,2 +3,3 @@ fn\n ctx\n-old\n+new\n+more\n";
        let d = parse_patch(p);
        assert_eq!(d.lines[0].kind, LineKind::Hunk);
        assert_eq!(d.lines[1].old_no, Some(3));
        assert_eq!(d.lines[2].kind, LineKind::Removed);
        assert_eq!(d.lines[2].old_no, Some(4));
        assert_eq!(d.lines[4].new_no, Some(5));
    }
}
