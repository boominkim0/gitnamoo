//! Conflict resolution: which operation (merge, rebase, cherry-pick, revert)
//! is in progress, which files conflict, taking one side, picking a side per
//! conflict region, and continuing or aborting the operation.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

use crate::cli;

fn git(workdir: &Path) -> Command {
    let mut c = Command::new("git");
    cli::no_window(&mut c);
    c.current_dir(workdir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        // `--continue` may open an editor for the commit message: accept it as is.
        .env("GIT_EDITOR", "true")
        .arg("-c")
        .arg("core.quotepath=false")
        .stdin(Stdio::null());
    c
}

fn run(workdir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git(workdir).args(args).output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = if err.trim().is_empty() { String::from_utf8_lossy(&out.stdout) } else { err };
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), msg.trim());
    }
    Ok(out.stdout)
}

// ---------------------------------------------------------------- operation

/// A multi-step operation that stopped and waits for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    /// Rebase at step `done` of `total` (0 when unknown).
    Rebase { done: u32, total: u32 },
    CherryPick,
    Revert,
}

impl Operation {
    /// Name shown in the conflict band, e.g. "리베이스 중 2/5".
    pub fn label(self) -> String {
        match self {
            Self::Merge => "병합 중".into(),
            Self::Rebase { done, total } if total > 0 => format!("리베이스 중 {done}/{total}"),
            Self::Rebase { .. } => "리베이스 중".into(),
            Self::CherryPick => "체리픽 중".into(),
            Self::Revert => "되돌리기 중".into(),
        }
    }

    /// Name of the operation itself ("병합", "리베이스", …).
    pub fn name(self) -> &'static str {
        match self {
            Self::Merge => "병합",
            Self::Rebase { .. } => "리베이스",
            Self::CherryPick => "체리픽",
            Self::Revert => "되돌리기",
        }
    }

    /// Short names of git's "ours" and "theirs". During a rebase git replays
    /// my commits onto the other branch, so "ours" is the branch being
    /// rebased onto and "theirs" is my commit.
    pub fn sides(self) -> (&'static str, &'static str) {
        match self {
            Self::Rebase { .. } => ("기준 브랜치", "내 커밋"),
            _ => ("내 것", "상대 것"),
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase { .. } => "rebase",
            Self::CherryPick => "cherry-pick",
            Self::Revert => "revert",
        }
    }
}

fn git_dir(workdir: &Path) -> Result<PathBuf> {
    let out = run(workdir, &["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()))
}

fn read_num(path: &Path) -> u32 {
    std::fs::read_to_string(path).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// The operation in progress, judged from the files git leaves in `.git`.
pub fn operation_in(git_dir: &Path) -> Option<Operation> {
    let merge = git_dir.join("rebase-merge");
    if merge.is_dir() {
        return Some(Operation::Rebase { done: read_num(&merge.join("msgnum")), total: read_num(&merge.join("end")) });
    }
    let apply = git_dir.join("rebase-apply");
    if apply.is_dir() {
        return Some(Operation::Rebase { done: read_num(&apply.join("next")), total: read_num(&apply.join("last")) });
    }
    if git_dir.join("MERGE_HEAD").exists() {
        return Some(Operation::Merge);
    }
    if git_dir.join("CHERRY_PICK_HEAD").exists() {
        return Some(Operation::CherryPick);
    }
    if git_dir.join("REVERT_HEAD").exists() {
        return Some(Operation::Revert);
    }
    None
}

pub fn operation(workdir: &Path) -> Option<Operation> {
    git_dir(workdir).ok().and_then(|d| operation_in(&d))
}

// -------------------------------------------------------------------- files

/// How a file conflicts (`git status` XY code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    /// UU: changed on both sides.
    BothModified,
    /// AA: added on both sides.
    BothAdded,
    /// DD: deleted on both sides.
    BothDeleted,
    /// AU: added by us.
    AddedByUs,
    /// UA: added by them.
    AddedByThem,
    /// DU: deleted by us.
    DeletedByUs,
    /// UD: deleted by them.
    DeletedByThem,
}

impl ConflictKind {
    fn from_code(x: u8, y: u8) -> Option<Self> {
        Some(match (x, y) {
            (b'U', b'U') => Self::BothModified,
            (b'A', b'A') => Self::BothAdded,
            (b'D', b'D') => Self::BothDeleted,
            (b'A', b'U') => Self::AddedByUs,
            (b'U', b'A') => Self::AddedByThem,
            (b'D', b'U') => Self::DeletedByUs,
            (b'U', b'D') => Self::DeletedByThem,
            _ => return None,
        })
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::BothModified => "UU",
            Self::BothAdded => "AA",
            Self::BothDeleted => "DD",
            Self::AddedByUs => "AU",
            Self::AddedByThem => "UA",
            Self::DeletedByUs => "DU",
            Self::DeletedByThem => "UD",
        }
    }

    /// Plain description using the operation's side names.
    pub fn describe(self, op: Option<Operation>) -> String {
        let (ours, theirs) = op.unwrap_or(Operation::Merge).sides();
        match self {
            Self::BothModified => "양쪽에서 고침".into(),
            Self::BothAdded => "양쪽에서 새로 만듦".into(),
            Self::BothDeleted => "양쪽에서 삭제".into(),
            Self::AddedByUs => format!("{ours}에서 새로 만듦"),
            Self::AddedByThem => format!("{theirs}에서 새로 만듦"),
            Self::DeletedByUs => format!("{ours}에서 삭제"),
            Self::DeletedByThem => format!("{theirs}에서 삭제"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictFile {
    pub path: String,
    pub kind: ConflictKind,
}

/// Unmerged paths from `git status --porcelain=v1 -z` output.
pub fn parse_conflicts(out: &[u8]) -> Vec<ConflictFile> {
    let mut files = Vec::new();
    let mut fields = out.split(|b| *b == 0).filter(|f| f.len() >= 3);
    while let Some(f) = fields.next() {
        if f[0] == b'R' || f[0] == b'C' {
            fields.next();
            continue;
        }
        if let Some(kind) = ConflictKind::from_code(f[0], f[1]) {
            files.push(ConflictFile { path: String::from_utf8_lossy(&f[3..]).into_owned(), kind });
        }
    }
    files
}

pub fn conflicts(workdir: &Path) -> Result<Vec<ConflictFile>> {
    Ok(parse_conflicts(&run(workdir, &["status", "--porcelain=v1", "-z", "--untracked-files=no"])?))
}

/// Everything the conflict band needs, read in one go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub op: Option<Operation>,
    pub files: Vec<ConflictFile>,
}

pub fn state(workdir: &Path) -> Result<State> {
    Ok(State { op: operation(workdir), files: conflicts(workdir)? })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// git's "ours" (index stage 2).
    Ours,
    /// git's "theirs" (index stage 3).
    Theirs,
}

/// Resolve `path` with one side's whole version. If that side deleted the
/// file, the file is removed.
pub fn take_side(workdir: &Path, path: &str, side: Side) -> Result<()> {
    let stage = if side == Side::Ours { "2" } else { "3" };
    let out = run(workdir, &["ls-files", "-u", "--", path])?;
    let has = String::from_utf8_lossy(&out)
        .lines()
        .any(|l| l.split_whitespace().nth(2) == Some(stage));
    if has {
        let flag = if side == Side::Ours { "--ours" } else { "--theirs" };
        run(workdir, &["checkout", flag, "--", path])?;
        run(workdir, &["add", "--", path]).map(|_| ())
    } else {
        run(workdir, &["rm", "-q", "--", path]).map(|_| ())
    }
}

/// Mark `path` as resolved with its current working-tree contents (or its absence).
pub fn mark_resolved(workdir: &Path, path: &str) -> Result<()> {
    run(workdir, &["add", "-A", "--", path]).map(|_| ())
}

/// `git <op> --continue`, accepting the prepared commit message.
pub fn continue_op(workdir: &Path, op: Operation) -> Result<()> {
    run(workdir, &[op.verb(), "--continue"]).map(|_| ())
}

/// `git <op> --abort`: back to where the operation started.
pub fn abort_op(workdir: &Path, op: Operation) -> Result<()> {
    run(workdir, &[op.verb(), "--abort"]).map(|_| ())
}

// ------------------------------------------------------------------ markers

/// A piece of a file with conflict markers. Lines keep their line endings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Common(Vec<String>),
    Conflict(Region),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    /// `<<<<<<< label` line.
    pub ours_marker: String,
    pub ours: Vec<String>,
    /// `||||||| label` line and the base lines (diff3 style), if present.
    pub base: Option<(String, Vec<String>)>,
    /// `=======` line.
    pub separator: String,
    pub theirs: Vec<String>,
    /// `>>>>>>> label` line.
    pub theirs_marker: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Ours,
    Theirs,
    /// Ours followed by theirs.
    Both,
}

fn is_marker(line: &str, c: char) -> bool {
    let body = line.trim_end_matches(['\n', '\r']);
    let mut chars = body.chars();
    (0..7).all(|_| chars.next() == Some(c)) && matches!(chars.next(), None | Some(' '))
}

/// Split `text` into common parts and conflict regions. A region whose
/// markers are incomplete is kept as common text.
pub fn parse_markers(text: &str) -> Vec<Segment> {
    enum At {
        Ours,
        Base,
        Theirs,
    }
    let mut out: Vec<Segment> = Vec::new();
    let mut common: Vec<String> = Vec::new();
    // Region being read and every raw line of it (to restore if it never closes).
    let mut cur: Option<(Region, At, Vec<String>)> = None;
    for line in text.split_inclusive('\n') {
        let s = line.to_string();
        match cur.as_mut() {
            None if is_marker(line, '<') => {
                let region = Region {
                    ours_marker: s.clone(),
                    ours: Vec::new(),
                    base: None,
                    separator: String::new(),
                    theirs: Vec::new(),
                    theirs_marker: String::new(),
                };
                cur = Some((region, At::Ours, vec![s]));
            }
            None => common.push(s),
            Some((region, at, raw)) => {
                raw.push(s.clone());
                match at {
                    At::Ours if is_marker(line, '|') => {
                        region.base = Some((s, Vec::new()));
                        *at = At::Base;
                    }
                    At::Ours | At::Base if is_marker(line, '=') => {
                        region.separator = s;
                        *at = At::Theirs;
                    }
                    At::Ours => region.ours.push(s),
                    At::Base => region.base.as_mut().expect("base").1.push(s),
                    At::Theirs if is_marker(line, '>') => {
                        region.theirs_marker = s;
                        let (region, _, _) = cur.take().expect("region");
                        if !common.is_empty() {
                            out.push(Segment::Common(std::mem::take(&mut common)));
                        }
                        out.push(Segment::Conflict(region));
                    }
                    At::Theirs => region.theirs.push(s),
                }
            }
        }
    }
    if let Some((_, _, raw)) = cur {
        common.extend(raw);
    }
    if !common.is_empty() {
        out.push(Segment::Common(common));
    }
    out
}

/// Number of conflict regions in `segments`.
pub fn region_count(segments: &[Segment]) -> usize {
    segments.iter().filter(|s| matches!(s, Segment::Conflict(_))).count()
}

/// File text with region `ix` (counting regions only) replaced by `pick`;
/// every other region keeps its markers.
pub fn resolve_region(segments: &[Segment], ix: usize, pick: Pick) -> String {
    let mut out = String::new();
    let mut n = 0;
    for seg in segments {
        match seg {
            Segment::Common(lines) => lines.iter().for_each(|l| out.push_str(l)),
            Segment::Conflict(r) if n == ix => {
                n += 1;
                let mut take = |lines: &[String]| lines.iter().for_each(|l| out.push_str(l));
                match pick {
                    Pick::Ours => take(&r.ours),
                    Pick::Theirs => take(&r.theirs),
                    Pick::Both => {
                        take(&r.ours);
                        // Keep the two sides on separate lines.
                        if r.ours.last().is_some_and(|l| !l.ends_with('\n')) && !r.theirs.is_empty() {
                            out.push('\n');
                        }
                        out.extend(r.theirs.iter().map(String::as_str));
                    }
                }
            }
            Segment::Conflict(r) => {
                n += 1;
                out.push_str(&r.ours_marker);
                r.ours.iter().for_each(|l| out.push_str(l));
                if let Some((marker, lines)) = &r.base {
                    out.push_str(marker);
                    lines.iter().for_each(|l| out.push_str(l));
                }
                out.push_str(&r.separator);
                r.theirs.iter().for_each(|l| out.push_str(l));
                out.push_str(&r.theirs_marker);
            }
        }
    }
    out
}

/// Rewrite the working-tree file `path` with region `ix` resolved by `pick`.
/// The file is re-read so the change applies to what is on disk now.
pub fn pick_region(workdir: &Path, path: &str, ix: usize, pick: Pick) -> Result<()> {
    let file = workdir.join(path);
    let text = std::fs::read(&file)?;
    let Ok(text) = String::from_utf8(text) else { bail!("UTF-8 이 아닌 파일은 구간을 고를 수 없습니다") };
    let segments = parse_markers(&text);
    if ix >= region_count(&segments) {
        bail!("충돌 구간을 찾지 못했습니다. 파일이 바뀌었을 수 있습니다");
    }
    std::fs::write(&file, resolve_region(&segments, ix, pick))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "top\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\nmiddle\n<<<<<<< HEAD\na\n||||||| base\no\n=======\nb1\nb2\n>>>>>>> feature\nend\n";

    #[test]
    fn parses_regions_and_common_text() {
        let s = parse_markers(FILE);
        assert_eq!(s.len(), 5);
        assert_eq!(region_count(&s), 2);
        assert_eq!(s[0], Segment::Common(vec!["top\n".into()]));
        let Segment::Conflict(r) = &s[1] else { panic!() };
        assert_eq!(r.ours, vec!["mine\n"]);
        assert_eq!(r.theirs, vec!["theirs\n"]);
        assert_eq!(r.ours_marker, "<<<<<<< HEAD\n");
        assert!(r.base.is_none());
        let Segment::Conflict(r) = &s[3] else { panic!() };
        assert_eq!(r.base, Some(("||||||| base\n".into(), vec!["o\n".into()])));
        assert_eq!(r.theirs, vec!["b1\n", "b2\n"]);
    }

    #[test]
    fn resolving_one_region_keeps_the_other() {
        let s = parse_markers(FILE);
        let t = resolve_region(&s, 0, Pick::Theirs);
        assert!(t.starts_with("top\ntheirs\nmiddle\n<<<<<<< HEAD\na\n||||||| base\no\n=======\n"), "{t}");
        assert_eq!(region_count(&parse_markers(&t)), 1);
        let t = resolve_region(&s, 1, Pick::Ours);
        assert!(t.ends_with("middle\na\nend\n"), "{t}");
        assert!(t.contains("<<<<<<< HEAD\nmine\n"));
        let t = resolve_region(&s, 1, Pick::Both);
        assert!(t.ends_with("middle\na\nb1\nb2\nend\n"), "{t}");
    }

    #[test]
    fn untouched_text_round_trips() {
        let s = parse_markers(FILE);
        // Resolving a region that does not exist rewrites the file unchanged.
        assert_eq!(resolve_region(&s, 9, Pick::Ours), FILE);
    }

    #[test]
    fn unclosed_region_stays_text() {
        let text = "a\n<<<<<<< HEAD\nb\n=======\nc\n";
        let s = parse_markers(text);
        assert_eq!(region_count(&s), 0);
        assert_eq!(resolve_region(&s, 0, Pick::Ours), text);
    }

    #[test]
    fn markers_need_seven_chars() {
        assert!(is_marker("<<<<<<< HEAD\n", '<'));
        assert!(is_marker("=======\r\n", '='));
        assert!(!is_marker("<<<<<<<< x\n", '<'));
        assert!(!is_marker("<<<<<< x\n", '<'));
        assert!(!is_marker("=======x\n", '='));
    }

    #[test]
    fn crlf_and_missing_final_newline() {
        let text = "<<<<<<< HEAD\r\nx\r\n=======\r\ny\r\n>>>>>>> b\r\n";
        let s = parse_markers(text);
        assert_eq!(resolve_region(&s, 0, Pick::Both), "x\r\ny\r\n");
        let text = "<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> b";
        assert_eq!(resolve_region(&parse_markers(text), 0, Pick::Theirs), "y\n");
    }

    #[test]
    fn status_codes() {
        let out = b"UU a.txt\0AA b.txt\0DU c.txt\0UD d.txt\0M  e.txt\0R  new\0old\0DD f\0AU g\0UA h\0";
        let files = parse_conflicts(out);
        let codes: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.kind.code())).collect();
        assert_eq!(
            codes,
            vec![("a.txt", "UU"), ("b.txt", "AA"), ("c.txt", "DU"), ("d.txt", "UD"), ("f", "DD"), ("g", "AU"), ("h", "UA")]
        );
    }

    #[test]
    fn side_names_flip_during_rebase() {
        assert_eq!(Operation::Merge.sides(), ("내 것", "상대 것"));
        assert_eq!(Operation::Rebase { done: 1, total: 3 }.sides(), ("기준 브랜치", "내 커밋"));
        assert_eq!(Operation::Rebase { done: 2, total: 5 }.label(), "리베이스 중 2/5");
        assert_eq!(Operation::Rebase { done: 0, total: 0 }.label(), "리베이스 중");
        assert_eq!(Operation::Revert.name(), "되돌리기");
        assert_eq!(ConflictKind::DeletedByUs.describe(Some(Operation::Rebase { done: 0, total: 0 })), "기준 브랜치에서 삭제");
        assert_eq!(ConflictKind::DeletedByThem.describe(None), "상대 것에서 삭제");
    }

    #[test]
    fn operation_from_git_dir_files() {
        let dir = std::env::temp_dir().join(format!("gitnamoo-op-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(operation_in(&dir), None);
        std::fs::write(dir.join("CHERRY_PICK_HEAD"), "x").unwrap();
        assert_eq!(operation_in(&dir), Some(Operation::CherryPick));
        std::fs::write(dir.join("MERGE_HEAD"), "x").unwrap();
        assert_eq!(operation_in(&dir), Some(Operation::Merge));
        std::fs::create_dir_all(dir.join("rebase-merge")).unwrap();
        std::fs::write(dir.join("rebase-merge/msgnum"), "2\n").unwrap();
        std::fs::write(dir.join("rebase-merge/end"), "4\n").unwrap();
        assert_eq!(operation_in(&dir), Some(Operation::Rebase { done: 2, total: 4 }));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
