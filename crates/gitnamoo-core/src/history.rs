//! Commits screen helpers: commit search, file history, blame, tags,
//! signatures, submodules and Git LFS pointer detection.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};
use gix::ObjectId;

use crate::cli::{ChangeKind, FileChange, FileDiff, LineKind, no_window};

/// `git` in `workdir` with the same environment as `cli`.
pub(crate) fn git(workdir: &Path) -> Command {
    let mut c = Command::new("git");
    no_window(&mut c);
    c.current_dir(workdir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .arg("-c")
        .arg("core.quotepath=false")
        .stdin(Stdio::null());
    c
}

pub(crate) fn run(workdir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git(workdir).args(args).output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), err.trim());
    }
    Ok(out.stdout)
}

fn oid(hex: &str) -> Option<ObjectId> {
    ObjectId::from_hex(hex.trim().as_bytes()).ok()
}

// ------------------------------------------------------------------- search

/// What the commit search box asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Empty,
    /// Every term must appear in the subject, author or e-mail, or be a
    /// prefix of the commit hash. Terms are lower-case.
    Text(Vec<String>),
    /// `path:<file>`: commits that changed this path.
    Path(String),
}

pub fn parse_query(input: &str) -> Query {
    let q = input.trim();
    if let Some(p) = q.strip_prefix("path:") {
        let p = p.trim();
        return if p.is_empty() { Query::Empty } else { Query::Path(p.to_string()) };
    }
    let terms: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() { Query::Empty } else { Query::Text(terms) }
}

/// Author, e-mail and subject of every commit, for searching without opening
/// each commit object (git/git: ~87k commits, a few MB).
#[derive(Default)]
pub struct CommitIndex {
    ids: Vec<ObjectId>,
    /// Lower-case `author\x1femail\x1fsubject`.
    text: Vec<Box<str>>,
}

impl CommitIndex {
    /// Every commit reachable from any ref (like the commit graph).
    pub fn load(workdir: &Path) -> Result<Self> {
        let out = run(workdir, &["log", "--all", "--format=%H%x1f%an%x1f%ae%x1f%s%x1e"])?;
        Ok(Self::parse(&out))
    }

    pub fn parse(out: &[u8]) -> Self {
        let mut index = Self::default();
        for rec in String::from_utf8_lossy(out).split('\x1e') {
            let rec = rec.trim_start_matches('\n');
            let Some((hex, rest)) = rec.split_once('\x1f') else { continue };
            let Some(id) = oid(hex) else { continue };
            index.ids.push(id);
            index.text.push(rest.to_lowercase().into());
        }
        index
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Commits matching all `terms` (lower-case), in index order.
    pub fn search(&self, terms: &[String]) -> Vec<ObjectId> {
        let hexlike: Vec<bool> = terms.iter().map(|t| t.len() >= 4 && t.chars().all(|c| c.is_ascii_hexdigit())).collect();
        let mut buf = String::new();
        let mut out = Vec::new();
        for (id, text) in self.ids.iter().zip(&self.text) {
            let mut hex_ready = false;
            let all = terms.iter().zip(&hexlike).all(|(t, &h)| {
                if text.contains(t.as_str()) {
                    return true;
                }
                if !h {
                    return false;
                }
                if !hex_ready {
                    buf.clear();
                    buf.push_str(&id.to_string());
                    hex_ready = true;
                }
                buf.starts_with(t.as_str())
            });
            if all {
                out.push(*id);
            }
        }
        out
    }
}

/// Commits (on any ref) that changed `path` — the `path:` search.
pub fn commits_touching(workdir: &Path, path: &str) -> Result<Vec<ObjectId>> {
    let out = run(workdir, &["log", "--all", "--format=%H", "--", path])?;
    Ok(String::from_utf8_lossy(&out).lines().filter_map(oid).collect())
}

// ------------------------------------------------------------- file history

#[derive(Clone, Debug)]
pub struct FileLogEntry {
    pub id: ObjectId,
    pub parent: Option<ObjectId>,
    pub author: String,
    pub time: i64,
    pub summary: String,
    /// The file as changed by this commit (its path then, for renames).
    pub file: FileChange,
}

/// Commits on the current branch that changed `path`, newest first,
/// following renames.
pub fn file_log(workdir: &Path, path: &str, limit: usize) -> Result<Vec<FileLogEntry>> {
    let n = format!("-n{limit}");
    let out = run(
        workdir,
        &["log", "--follow", "-M", &n, "--format=%x1e%H%x1f%P%x1f%an%x1f%at%x1f%s", "--name-status", "--", path],
    )?;
    Ok(parse_file_log(&out))
}

fn parse_file_log(out: &[u8]) -> Vec<FileLogEntry> {
    let text = String::from_utf8_lossy(out);
    let mut list = Vec::new();
    for rec in text.split('\x1e') {
        let mut lines = rec.lines();
        let Some(header) = lines.next() else { continue };
        let f: Vec<&str> = header.split('\x1f').collect();
        let [hex, parents, author, time, summary] = f[..] else { continue };
        let Some(id) = oid(hex) else { continue };
        // Merges show no name-status line: they are left out.
        let Some(status) = lines.find(|l| l.contains('\t')) else { continue };
        let mut cols = status.split('\t');
        let letter = cols.next().and_then(|s| s.bytes().next()).unwrap_or(b'M');
        let kind = match letter {
            b'A' => ChangeKind::Added,
            b'D' => ChangeKind::Deleted,
            b'R' => ChangeKind::Renamed,
            b'C' => ChangeKind::Copied,
            b'T' => ChangeKind::TypeChanged,
            _ => ChangeKind::Modified,
        };
        let first = cols.next().unwrap_or("").to_string();
        let file = match (kind, cols.next()) {
            (ChangeKind::Renamed | ChangeKind::Copied, Some(new)) => FileChange { kind, path: new.to_string(), old_path: Some(first) },
            _ => FileChange { kind, path: first, old_path: None },
        };
        list.push(FileLogEntry {
            id,
            parent: parents.split_whitespace().next().and_then(oid),
            author: author.to_string(),
            time: time.trim().parse().unwrap_or(0),
            summary: summary.to_string(),
            file,
        });
    }
    list
}

// -------------------------------------------------------------------- blame

#[derive(Clone, Debug)]
pub struct BlameCommit {
    pub id: ObjectId,
    pub author: String,
    pub time: i64,
    pub summary: String,
}

impl BlameCommit {
    /// Lines changed in the working folder that are not committed yet.
    pub fn is_uncommitted(&self) -> bool {
        self.id.is_null()
    }
}

/// Who last changed each line of a file.
#[derive(Clone, Debug, Default)]
pub struct Blame {
    pub commits: Vec<BlameCommit>,
    /// (index into `commits`, line text), in file order.
    pub lines: Vec<(u32, Box<str>)>,
}

impl Blame {
    /// The first line of a run of lines from the same commit.
    pub fn starts_group(&self, line: usize) -> bool {
        line == 0 || self.lines.get(line).map(|l| l.0) != self.lines.get(line - 1).map(|l| l.0)
    }

    pub fn commit_of(&self, line: usize) -> Option<&BlameCommit> {
        self.commits.get(self.lines.get(line)?.0 as usize)
    }
}

/// `git blame` of `path` as of commit `rev`.
pub fn blame(workdir: &Path, rev: ObjectId, path: &str) -> Result<Blame> {
    let r = rev.to_string();
    let out = run(workdir, &["blame", "--porcelain", &r, "--", path])?;
    Ok(parse_blame(&out))
}

/// Blame of the file as it is in the working folder: lines not committed yet
/// belong to the all-zero commit (see [`BlameCommit::is_uncommitted`]).
pub fn blame_worktree(workdir: &Path, path: &str) -> Result<Blame> {
    let out = run(workdir, &["blame", "--porcelain", "--", path])?;
    Ok(parse_blame(&out))
}

pub fn parse_blame(out: &[u8]) -> Blame {
    let text = String::from_utf8_lossy(out);
    let mut blame = Blame::default();
    let mut by_id: std::collections::HashMap<ObjectId, u32> = std::collections::HashMap::new();
    let mut current: Option<u32> = None;
    for line in text.split('\n') {
        if let Some(content) = line.strip_prefix('\t') {
            if let Some(c) = current {
                blame.lines.push((c, content.replace('\t', "    ").into()));
            }
            continue;
        }
        let Some(c) = current else {
            current = header(line, &mut blame, &mut by_id);
            continue;
        };
        // Either key/value details of the current commit or the next header.
        if let Some(next) = header(line, &mut blame, &mut by_id) {
            current = Some(next);
            continue;
        }
        let info = &mut blame.commits[c as usize];
        if let Some(v) = line.strip_prefix("author ") {
            info.author = v.to_string();
        } else if let Some(v) = line.strip_prefix("author-time ") {
            info.time = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("summary ") {
            info.summary = v.to_string();
        }
    }
    blame
}

/// `<40 hex> <orig line> <final line> [<count>]` → index of that commit.
fn header(line: &str, blame: &mut Blame, by_id: &mut std::collections::HashMap<ObjectId, u32>) -> Option<u32> {
    let mut parts = line.split(' ');
    let hex = parts.next()?;
    if hex.len() != 40 {
        return None;
    }
    let id = oid(hex)?;
    let nums = parts.filter(|p| p.parse::<u32>().is_ok()).count();
    if !(2..=3).contains(&nums) {
        return None;
    }
    Some(*by_id.entry(id).or_insert_with(|| {
        blame.commits.push(BlameCommit { id, author: String::new(), time: 0, summary: String::new() });
        blame.commits.len() as u32 - 1
    }))
}

// --------------------------------------------------------------------- tags

/// Create a tag on `rev`. With a message it is an annotated tag.
pub fn create_tag(workdir: &Path, name: &str, rev: &str, message: Option<&str>) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        bail!("태그 이름을 입력해주세요");
    }
    match message.map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) => run(workdir, &["tag", "-a", name, "-m", m, rev]).map(|_| ()),
        None => run(workdir, &["tag", name, rev]).map(|_| ()),
    }
}

/// Where tags are pushed: the current branch's upstream remote, else
/// `origin`, else the only remote.
pub fn tag_remote(workdir: &Path) -> Result<String> {
    let text = |args: &[&str]| run(workdir, args).map(|o| String::from_utf8_lossy(&o).trim().to_string()).ok();
    if let Some(branch) = text(&["symbolic-ref", "-q", "--short", "HEAD"]).filter(|b| !b.is_empty())
        && let Some(remote) = text(&["config", "--get", &format!("branch.{branch}.remote")]).filter(|r| !r.is_empty() && r != ".")
    {
        return Ok(remote);
    }
    let remotes: Vec<String> = text(&["remote"]).unwrap_or_default().lines().map(str::to_string).collect();
    if remotes.iter().any(|r| r == "origin") {
        return Ok("origin".into());
    }
    match remotes.first() {
        Some(r) => Ok(r.clone()),
        None => bail!("원격 저장소가 없어 태그를 올릴 수 없습니다"),
    }
}

/// `git push <remote> <tag>`; returns the remote used.
pub fn push_tag(workdir: &Path, tag: &str) -> Result<String> {
    let remote = tag_remote(workdir)?;
    let r = format!("refs/tags/{tag}");
    run(workdir, &["push", &remote, &r])?;
    Ok(remote)
}

// --------------------------------------------------------------- signatures

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signature {
    /// `G`: good signature from a trusted key.
    Verified,
    /// `B`: the signature does not match the commit.
    Bad,
    /// Signed, but the key could not be checked (`U`, `X`, `Y`, `R`, `E`).
    Unverified,
}

impl Signature {
    pub fn label(self) -> &'static str {
        match self {
            Signature::Verified => "서명 확인됨",
            Signature::Bad => "서명이 올바르지 않음",
            Signature::Unverified => "서명 있음(확인 못 함)",
        }
    }
}

/// `%G?` → signature state; `None` for an unsigned commit (`N`).
pub fn parse_signature(code: &str) -> Option<Signature> {
    match code.trim() {
        "G" => Some(Signature::Verified),
        "B" => Some(Signature::Bad),
        "" | "N" => None,
        _ => Some(Signature::Unverified),
    }
}

pub fn signature(workdir: &Path, id: ObjectId) -> Result<Option<Signature>> {
    let r = id.to_string();
    let out = run(workdir, &["log", "-1", "--format=%G?", &r])?;
    Ok(parse_signature(&String::from_utf8_lossy(&out)))
}

// --------------------------------------------------------------- submodules

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmoduleState {
    UpToDate,
    /// `-`: not initialised (nothing checked out).
    NotInitialized,
    /// `+`: checked out at a different commit than recorded.
    Changed,
    /// `U`: merge conflict.
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submodule {
    pub path: String,
    pub commit: String,
    pub state: SubmoduleState,
}

/// Submodules of the repository (empty, without running git, when there is no `.gitmodules`).
pub fn submodules(workdir: &Path) -> Result<Vec<Submodule>> {
    if !workdir.join(".gitmodules").exists() {
        return Ok(Vec::new());
    }
    let out = run(workdir, &["submodule", "status"])?;
    Ok(parse_submodules(&out))
}

pub fn parse_submodules(out: &[u8]) -> Vec<Submodule> {
    String::from_utf8_lossy(out)
        .lines()
        .filter_map(|line| {
            let mut chars = line.chars();
            let state = match chars.next()? {
                '-' => SubmoduleState::NotInitialized,
                '+' => SubmoduleState::Changed,
                'U' => SubmoduleState::Conflict,
                _ => SubmoduleState::UpToDate,
            };
            let rest = chars.as_str();
            let (commit, rest) = rest.split_once(' ')?;
            // `path (describe)` — the description is optional.
            let path = match rest.rfind(" (") {
                Some(i) if rest.ends_with(')') => &rest[..i],
                _ => rest,
            };
            Some(Submodule { path: path.to_string(), commit: commit.to_string(), state })
        })
        .collect()
}

pub fn update_submodules(workdir: &Path) -> Result<()> {
    run(workdir, &["submodule", "update", "--init", "--recursive"]).map(|_| ())
}

// ---------------------------------------------------------------------- LFS

const LFS_VERSION: &str = "version https://git-lfs.github.com/spec/";

/// A Git LFS pointer file: the small text file stored in Git in place of the
/// real content (`version …`, `oid sha256:…`, `size …`).
pub fn is_lfs_pointer(bytes: &[u8]) -> bool {
    if bytes.len() > 1024 {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else { return false };
    let mut lines = text.lines();
    if !lines.next().is_some_and(|l| l.starts_with(LFS_VERSION)) {
        return false;
    }
    let (mut oid, mut size) = (false, false);
    for l in lines {
        oid |= l.strip_prefix("oid sha256:").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        size |= l.strip_prefix("size ").is_some_and(|n| n.parse::<u64>().is_ok());
    }
    oid && size
}

/// Does this diff show an LFS pointer (its new side, or the old side for a deletion)?
pub fn diff_is_lfs_pointer(diff: &FileDiff) -> bool {
    let side = |keep: LineKind| {
        diff.lines
            .iter()
            .filter(|l| l.kind == keep || l.kind == LineKind::Context)
            .map(|l| &*l.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let new = side(LineKind::Added);
    if !new.is_empty() {
        return is_lfs_pointer(new.as_bytes());
    }
    is_lfs_pointer(side(LineKind::Removed).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parsing() {
        assert_eq!(parse_query("  "), Query::Empty);
        assert_eq!(parse_query("Fix  Login"), Query::Text(vec!["fix".into(), "login".into()]));
        assert_eq!(parse_query("path: src/a.rs"), Query::Path("src/a.rs".into()));
        assert_eq!(parse_query("path:"), Query::Empty);
    }

    #[test]
    fn index_search() {
        let a = "1111111111111111111111111111111111111111";
        let b = "abcdef0000000000000000000000000000000000";
        let out = format!("{a}\x1fKim\x1fkim@x.com\x1fFix login bug\x1e\n{b}\x1fLee\x1flee@y.com\x1f로그인 화면 추가\x1e\n");
        let ix = CommitIndex::parse(out.as_bytes());
        assert_eq!(ix.len(), 2);
        let ids = |q: &str| match parse_query(q) {
            Query::Text(t) => ix.search(&t).iter().map(|i| i.to_string()).collect::<Vec<_>>(),
            _ => panic!(),
        };
        assert_eq!(ids("LOGIN"), vec![a]);
        assert_eq!(ids("로그인"), vec![b]);
        assert_eq!(ids("lee"), vec![b]);
        assert_eq!(ids("abcdef"), vec![b], "hash prefix");
        assert_eq!(ids("kim fix"), vec![a], "all terms");
        assert!(ids("kim 로그인").is_empty());
    }

    #[test]
    fn file_log_parse() {
        let out = "\x1e1111111111111111111111111111111111111111\x1f2222222222222222222222222222222222222222\x1fKim\x1f100\x1fRename\n\nR090\told.rs\tnew.rs\n\
                   \x1e2222222222222222222222222222222222222222\x1f\x1fLee\x1f50\x1fAdd\n\nA\told.rs\n";
        let l = parse_file_log(out.as_bytes());
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].file.kind, ChangeKind::Renamed);
        assert_eq!(l[0].file.path, "new.rs");
        assert_eq!(l[0].file.old_path.as_deref(), Some("old.rs"));
        assert_eq!(l[0].parent.map(|p| p.to_string()), Some("2222222222222222222222222222222222222222".into()));
        assert_eq!((l[1].file.kind, l[1].parent, l[1].time), (ChangeKind::Added, None, 50));
    }

    #[test]
    fn blame_parse_groups() {
        let a = "1111111111111111111111111111111111111111";
        let b = "2222222222222222222222222222222222222222";
        let out = format!(
            "{a} 1 1 2\nauthor Kim\nauthor-time 100\nsummary first\nfilename f\n\tline one\n{a} 2 2\n\tline two\n\
             {b} 1 3 1\nauthor Lee\nauthor-time 200\nsummary second\nprevious {a} f\nfilename f\n\tline three\n{a} 3 4 1\n\tline four\n"
        );
        let bl = parse_blame(out.as_bytes());
        assert_eq!(bl.lines.len(), 4);
        assert_eq!(bl.commits.len(), 2);
        assert_eq!(&*bl.lines[2].1, "line three");
        assert_eq!(bl.commit_of(2).unwrap().author, "Lee");
        assert_eq!(bl.commit_of(3).unwrap().summary, "first");
        assert_eq!(bl.commit_of(0).unwrap().time, 100);
        let groups: Vec<bool> = (0..4).map(|i| bl.starts_group(i)).collect();
        assert_eq!(groups, vec![true, false, true, true]);
    }

    #[test]
    fn signature_codes() {
        assert_eq!(parse_signature("G\n"), Some(Signature::Verified));
        assert_eq!(parse_signature("B"), Some(Signature::Bad));
        assert_eq!(parse_signature("U"), Some(Signature::Unverified));
        assert_eq!(parse_signature("E"), Some(Signature::Unverified));
        assert_eq!(parse_signature("N"), None);
        assert_eq!(parse_signature(""), None);
    }

    #[test]
    fn submodule_status_parse() {
        let out = b" 1111111111111111111111111111111111111111 libs/a (v1.0)\n-2222222222222222222222222222222222222222 libs/b\n+3333333333333333333333333333333333333333 my lib (heads/main)\n";
        let s = parse_submodules(out);
        assert_eq!(s.len(), 3);
        assert_eq!((s[0].path.as_str(), s[0].state), ("libs/a", SubmoduleState::UpToDate));
        assert_eq!((s[1].path.as_str(), s[1].state), ("libs/b", SubmoduleState::NotInitialized));
        assert_eq!((s[2].path.as_str(), s[2].state), ("my lib", SubmoduleState::Changed));
        assert!(s[0].commit.starts_with("1111"));
    }

    #[test]
    fn lfs_pointer() {
        let p = "version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 12345\n";
        assert!(is_lfs_pointer(p.as_bytes()));
        assert!(!is_lfs_pointer(b"version 1\nsize 3\n"));
        assert!(!is_lfs_pointer(b"version https://git-lfs.github.com/spec/v1\nsize 12\n"), "needs an oid");
        assert!(!is_lfs_pointer(&[0u8; 2000]));
        let diff = crate::cli::parse_patch(format!("@@ -0,0 +1,3 @@\n+{}", p.lines().collect::<Vec<_>>().join("\n+")).as_bytes());
        assert!(diff_is_lfs_pointer(&diff));
        let deleted = crate::cli::parse_patch(format!("@@ -1,3 +0,0 @@\n-{}", p.lines().collect::<Vec<_>>().join("\n-")).as_bytes());
        assert!(diff_is_lfs_pointer(&deleted));
        assert!(!diff_is_lfs_pointer(&crate::cli::parse_patch(b"@@ -1 +1 @@\n-a\n+b\n")));
    }
}
