//! Partial staging: stage, unstage or discard one hunk or a few lines of a file,
//! plus amending the last commit.
//!
//! The working-tree diff is parsed into [`Patch`]; a smaller patch holding only
//! the chosen hunk or lines is built by pure functions and handed to
//! `git apply` on stdin.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

use crate::cli::{self, FileDiff, LineKind};

fn git(workdir: &Path) -> Command {
    let mut c = Command::new("git");
    cli::no_window(&mut c);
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

/// One `@@ … @@` block of a patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    /// Text after the second `@@` (function context), including the leading space.
    pub section: String,
    /// Body lines with their `' '`, `'+'`, `'-'` or `'\'` prefix, without the `\n`.
    pub lines: Vec<String>,
}

/// A single-file patch as printed by `git diff`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    /// `diff --git`, `index`, `---`, `+++` and mode lines.
    pub header: Vec<String>,
    pub hunks: Vec<Hunk>,
}

impl Patch {
    /// Parse `git diff` output for one file. `None` if it is not valid UTF-8
    /// (such files can still be staged as a whole).
    pub fn parse(out: &[u8]) -> Option<Patch> {
        let text = std::str::from_utf8(out).ok()?;
        let mut patch = Patch::default();
        // Split on '\n' only so a CRLF file keeps its '\r'.
        let mut lines: Vec<&str> = text.split('\n').collect();
        if lines.last() == Some(&"") {
            lines.pop();
        }
        for line in lines {
            if line.starts_with("@@") {
                patch.hunks.push(parse_hunk_header(line)?);
            } else if let Some(h) = patch.hunks.last_mut() {
                h.lines.push(line.to_string());
            } else {
                patch.header.push(line.to_string());
            }
        }
        Some(patch)
    }

    /// Whether single hunks or lines may be applied. New, deleted, renamed,
    /// copied and binary files are handled as whole files only.
    pub fn partial_ok(&self) -> bool {
        if self.hunks.is_empty() {
            return false;
        }
        !self.header.iter().any(|l| {
            ["new file mode", "deleted file mode", "rename from", "copy from", "similarity index", "Binary files", "GIT binary patch"]
                .iter()
                .any(|p| l.starts_with(p))
        })
    }

    /// Patch text holding only hunk `ix`.
    pub fn hunk_patch(&self, ix: usize) -> Option<String> {
        let hunk = self.hunks.get(ix)?;
        let mut out = self.header_text();
        write_hunk(&mut out, hunk);
        Some(out)
    }

    /// Patch text holding only the selected `+`/`-` lines, as `(hunk, line)` indices.
    ///
    /// With `reverse == false` the patch is meant for `git apply` forwards
    /// (staging): unselected `+` lines are dropped and unselected `-` lines
    /// become context. With `reverse == true` it is meant for `git apply
    /// --reverse` (unstaging, discarding): unselected `-` lines are dropped and
    /// unselected `+` lines become context. Hunk headers are recounted.
    /// `None` if no selected index names a `+` or `-` line.
    pub fn lines_patch(&self, selected: &BTreeSet<(usize, usize)>, reverse: bool) -> Option<String> {
        let mut out = self.header_text();
        let mut any = false;
        // Offset of the non-anchor side caused by earlier hunks in this patch.
        let mut shift: i64 = 0;
        for (hi, hunk) in self.hunks.iter().enumerate() {
            let picked = |li: usize| selected.contains(&(hi, li));
            let has_pick = hunk
                .lines
                .iter()
                .enumerate()
                .any(|(li, l)| picked(li) && (l.starts_with('+') || l.starts_with('-')));
            if !has_pick {
                continue;
            }
            any = true;
            let mut body = Vec::new();
            // Whether the previous body line was kept (so its "\ No newline" marker is too).
            let mut kept_prev = false;
            for (li, line) in hunk.lines.iter().enumerate() {
                let (sign, rest) = line.split_at(line.len().min(1));
                let kept = match sign {
                    "+" | "-" if picked(li) => Some(line.clone()),
                    // The side the patch is applied to keeps this line: it becomes context.
                    "-" if !reverse => Some(format!(" {rest}")),
                    "+" if reverse => Some(format!(" {rest}")),
                    "+" | "-" => None,
                    "\\" => kept_prev.then(|| line.clone()),
                    _ => Some(line.clone()),
                };
                kept_prev = kept.is_some();
                body.extend(kept);
            }
            let old_len = body.iter().filter(|l| l.starts_with(' ') || l.starts_with('-')).count() as u32;
            let new_len = body.iter().filter(|l| l.starts_with(' ') || l.starts_with('+')).count() as u32;
            // The anchor side (the one `git apply` matches against) keeps its
            // start; the other side moves with the lines dropped before it.
            let (old_start, new_start) = if reverse {
                (side_start(first_line(hunk.new_start, hunk.new_len) as i64 + shift, old_len), hunk.new_start)
            } else {
                (hunk.old_start, side_start(first_line(hunk.old_start, hunk.old_len) as i64 + shift, new_len))
            };
            shift += if reverse { old_len as i64 - new_len as i64 } else { new_len as i64 - old_len as i64 };
            write_hunk(
                &mut out,
                &Hunk { old_start, old_len, new_start, new_len, section: hunk.section.clone(), lines: body },
            );
        }
        any.then_some(out)
    }

    fn header_text(&self) -> String {
        let mut out = String::new();
        for l in &self.header {
            out.push_str(l);
            out.push('\n');
        }
        out
    }
}

/// First line covered by a side of a hunk (git writes `start` as the line
/// *before* the hunk when the side is empty).
fn first_line(start: u32, len: u32) -> u32 {
    if len == 0 { start + 1 } else { start }
}

fn side_start(first: i64, len: u32) -> u32 {
    let first = first.max(1);
    (if len == 0 { first - 1 } else { first }) as u32
}

fn write_hunk(out: &mut String, h: &Hunk) {
    out.push_str(&format!("@@ -{},{} +{},{} @@{}\n", h.old_start, h.old_len, h.new_start, h.new_len, h.section));
    for l in &h.lines {
        out.push_str(l);
        out.push('\n');
    }
}

/// `@@ -a[,b] +c[,d] @@ section`
fn parse_hunk_header(line: &str) -> Option<Hunk> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let (ranges, section) = (&rest[..end], &rest[end + 3..]);
    let mut parts = ranges.split(' ');
    let range = |s: &str, sign: char| -> Option<(u32, u32)> {
        let s = s.strip_prefix(sign)?;
        match s.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((s.parse().ok()?, 1)),
        }
    };
    let (old_start, old_len) = range(parts.next()?, '-')?;
    let (new_start, new_len) = range(parts.next()?, '+')?;
    Some(Hunk { old_start, old_len, new_start, new_len, section: section.to_string(), lines: Vec::new() })
}

/// What a row of a [`FileDiff`] made by [`cli::parse_patch`] stands for in the [`Patch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowTarget {
    /// File header or anything outside a hunk.
    None,
    /// The `@@` row of hunk `n`.
    Hunk(usize),
    /// Line `l` of hunk `h` (indexes [`Hunk::lines`]).
    Line(usize, usize),
}

/// Map each row of `diff` (from the same `git diff` output) to its hunk/line.
pub fn row_targets(diff: &FileDiff) -> Vec<RowTarget> {
    let mut out = Vec::with_capacity(diff.lines.len());
    let mut hunk: Option<usize> = None;
    let mut line = 0;
    for row in &diff.lines {
        if row.kind == LineKind::Hunk {
            let h = hunk.map_or(0, |h| h + 1);
            hunk = Some(h);
            line = 0;
            out.push(RowTarget::Hunk(h));
        } else if let Some(h) = hunk {
            out.push(RowTarget::Line(h, line));
            line += 1;
        } else {
            out.push(RowTarget::None);
        }
    }
    out
}

/// Raw `git diff` of one file: staged (index vs HEAD) or unstaged (worktree vs index).
pub fn raw_diff(workdir: &Path, path: &str, staged: bool) -> Result<Vec<u8>> {
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-M"];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", path]);
    run(workdir, &args)
}

/// Diff rows for display plus the parsed patch when parts of it can be applied.
pub fn load(workdir: &Path, path: &str, staged: bool) -> Result<(FileDiff, Option<Patch>)> {
    let out = raw_diff(workdir, path, staged)?;
    let diff = cli::parse_patch(&out);
    let patch = (!diff.truncated).then(|| Patch::parse(&out)).flatten().filter(Patch::partial_ok);
    Ok((diff, patch))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyTo {
    /// Add the patch to the index (`--cached`).
    Stage,
    /// Take the patch back out of the index (`--cached --reverse`).
    Unstage,
    /// Undo the patch in the working tree (`--reverse`).
    Discard,
}

/// Feed `patch` to `git apply` on stdin.
pub fn apply(workdir: &Path, patch: &str, to: ApplyTo) -> Result<()> {
    let mut args = vec!["apply", "--whitespace=nowarn"];
    match to {
        ApplyTo::Stage => args.push("--cached"),
        ApplyTo::Unstage => args.extend(["--cached", "--reverse"]),
        ApplyTo::Discard => args.push("--reverse"),
    }
    args.push("-");
    let mut child = git(workdir)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().expect("piped stdin").write_all(patch.as_bytes())?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("git apply 실패: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

// --------------------------------------------------------------------- amend

/// Full message of the HEAD commit (summary and body), trailing newlines trimmed.
pub fn last_commit_message(workdir: &Path) -> Result<String> {
    let out = run(workdir, &["log", "-1", "--format=%B"])?;
    Ok(String::from_utf8_lossy(&out).trim_end().to_string())
}

/// Whether HEAD is already on a remote-tracking branch (amending it would need a force push).
pub fn head_is_pushed(workdir: &Path) -> bool {
    run(workdir, &["branch", "-r", "--contains", "HEAD"]).is_ok_and(|out| !String::from_utf8_lossy(&out).trim().is_empty())
}

/// Replace the last commit with the index and `message` (`git commit --amend`).
pub fn commit_amend(workdir: &Path, message: &str) -> Result<()> {
    if message.trim().is_empty() {
        bail!("커밋 메시지를 입력해주세요");
    }
    run(workdir, &["commit", "-q", "--amend", "-m", message]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_HUNKS: &str = concat!(
        "diff --git a/f.txt b/f.txt\n",
        "index 1111111..2222222 100644\n",
        "--- a/f.txt\n",
        "+++ b/f.txt\n",
        "@@ -1,4 +1,4 @@ fn top\n",
        " a\n-b\n+B\n c\n d\n",
        "@@ -10,3 +10,5 @@\n",
        " j\n+k1\n+k2\n l\n m\n",
    );

    fn set(items: &[(usize, usize)]) -> BTreeSet<(usize, usize)> {
        items.iter().copied().collect()
    }

    #[test]
    fn parses_header_and_hunks() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        assert_eq!(p.header.len(), 4);
        assert_eq!(p.hunks.len(), 2);
        let h = &p.hunks[0];
        assert_eq!((h.old_start, h.old_len, h.new_start, h.new_len), (1, 4, 1, 4));
        assert_eq!(h.section, " fn top");
        assert_eq!(h.lines, vec![" a", "-b", "+B", " c", " d"]);
        assert_eq!(p.hunks[1].lines.len(), 5);
        assert!(p.partial_ok());
    }

    #[test]
    fn hunk_header_without_counts() {
        let h = parse_hunk_header("@@ -3 +3 @@").unwrap();
        assert_eq!((h.old_start, h.old_len, h.new_start, h.new_len), (3, 1, 3, 1));
        assert_eq!(h.section, "");
        assert!(parse_hunk_header("@@ garbage").is_none());
    }

    #[test]
    fn hunk_patch_is_header_plus_one_hunk() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        let s = p.hunk_patch(1).unwrap();
        assert!(s.starts_with("diff --git a/f.txt b/f.txt\n"));
        assert!(s.contains("@@ -10,3 +10,5 @@\n j\n+k1\n+k2\n l\n m\n"));
        assert!(!s.contains("fn top"));
        assert!(p.hunk_patch(2).is_none());
    }

    #[test]
    fn forward_lines_drop_unpicked_adds_and_keep_unpicked_removes() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        // Only "-b" of the first hunk: "+B" is dropped.
        let s = p.lines_patch(&set(&[(0, 1)]), false).unwrap();
        assert!(s.contains("@@ -1,4 +1,3 @@ fn top\n a\n-b\n c\n d\n"), "{s}");
        assert!(!s.contains("+B"));
        assert!(!s.contains("@@ -10"), "untouched hunk left out");
        // Only "+B": "-b" becomes context.
        let s = p.lines_patch(&set(&[(0, 2)]), false).unwrap();
        assert!(s.contains("@@ -1,4 +1,5 @@ fn top\n a\n b\n+B\n c\n d\n"), "{s}");
    }

    #[test]
    fn forward_lines_shift_later_hunks() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        // "-b" (−1 line) and "+k2" (+1) across both hunks.
        let s = p.lines_patch(&set(&[(0, 1), (1, 2)]), false).unwrap();
        assert!(s.contains("@@ -1,4 +1,3 @@ fn top\n"), "{s}");
        assert!(s.contains("@@ -10,3 +9,4 @@\n j\n+k2\n l\n m\n"), "{s}");
    }

    #[test]
    fn reverse_lines_keep_unpicked_adds_as_context() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        // Unstage only "+k1": "+k2" stays (as context), anchor is the new side.
        let s = p.lines_patch(&set(&[(1, 1)]), true).unwrap();
        assert!(s.contains("@@ -10,4 +10,5 @@\n j\n+k1\n k2\n l\n m\n"), "{s}");
        // Unstage only "+B": "-b" is dropped.
        let s = p.lines_patch(&set(&[(0, 2)]), true).unwrap();
        assert!(s.contains("@@ -1,3 +1,4 @@ fn top\n a\n+B\n c\n d\n"), "{s}");
    }

    #[test]
    fn reverse_lines_shift_old_side() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        // First hunk: only "+B" → old side has one line fewer than new.
        let s = p.lines_patch(&set(&[(0, 2), (1, 1)]), true).unwrap();
        assert!(s.contains("@@ -1,3 +1,4 @@"), "{s}");
        assert!(s.contains("@@ -9,4 +10,5 @@"), "{s}");
    }

    #[test]
    fn selecting_only_context_gives_nothing() {
        let p = Patch::parse(TWO_HUNKS.as_bytes()).unwrap();
        assert!(p.lines_patch(&set(&[(0, 0), (1, 0)]), false).is_none());
        assert!(p.lines_patch(&set(&[]), true).is_none());
    }

    #[test]
    fn pure_insertion_into_empty_side() {
        let text = "diff --git a/e b/e\nindex 1..2 100644\n--- a/e\n+++ b/e\n@@ -0,0 +1,2 @@\n+x\n+y\n";
        let p = Patch::parse(text.as_bytes()).unwrap();
        let s = p.lines_patch(&set(&[(0, 1)]), false).unwrap();
        assert!(s.ends_with("@@ -0,0 +1,1 @@\n+y\n"), "{s}");
        let s = p.lines_patch(&set(&[(0, 0)]), true).unwrap();
        assert!(s.ends_with("@@ -1,1 +1,2 @@\n+x\n y\n"), "{s}");
    }

    #[test]
    fn no_newline_marker_follows_its_line() {
        let text = "diff --git a/n b/n\nindex 1..2 100644\n--- a/n\n+++ b/n\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+b\n";
        let p = Patch::parse(text.as_bytes()).unwrap();
        // Stage only the added line: "-b" turns into context and keeps its marker.
        let s = p.lines_patch(&set(&[(0, 3)]), false).unwrap();
        assert!(s.ends_with("@@ -1,2 +1,3 @@\n a\n b\n\\ No newline at end of file\n+b\n"), "{s}");
        // Stage only the removal: "+b" goes, the marker stays with "-b".
        let s = p.lines_patch(&set(&[(0, 1)]), false).unwrap();
        assert!(s.ends_with("@@ -1,2 +1,1 @@\n a\n-b\n\\ No newline at end of file\n"), "{s}");
        // Unstage the removal (reverse): "-b" kept, marker kept.
        let s = p.lines_patch(&set(&[(0, 1)]), true).unwrap();
        assert!(s.contains("-b\n\\ No newline at end of file\n b\n"), "{s}");
    }

    #[test]
    fn dropped_line_drops_its_marker() {
        let text = "diff --git a/n b/n\nindex 1..2 100644\n--- a/n\n+++ b/n\n@@ -1 +1 @@\n-a\n+b\n\\ No newline at end of file\n";
        let p = Patch::parse(text.as_bytes()).unwrap();
        let s = p.lines_patch(&set(&[(0, 0)]), false).unwrap();
        assert!(s.ends_with("@@ -1,1 +0,0 @@\n-a\n"), "{s}");
    }

    #[test]
    fn crlf_is_kept() {
        let text = "diff --git a/w b/w\nindex 1..2 100644\n--- a/w\n+++ b/w\n@@ -1 +1 @@\n-a\r\n+b\r\n";
        let p = Patch::parse(text.as_bytes()).unwrap();
        assert_eq!(p.hunks[0].lines, vec!["-a\r", "+b\r"]);
        assert!(p.hunk_patch(0).unwrap().ends_with("-a\r\n+b\r\n"));
    }

    #[test]
    fn whole_file_only_cases() {
        for marker in ["new file mode 100644", "deleted file mode 100644", "rename from a", "Binary files a and b differ"] {
            let text = format!("diff --git a/x b/x\n{marker}\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n");
            assert!(!Patch::parse(text.as_bytes()).unwrap().partial_ok(), "{marker}");
        }
        assert!(!Patch::default().partial_ok());
        assert!(Patch::parse(&[0xff, 0xfe]).is_none(), "not UTF-8");
    }

    #[test]
    fn row_targets_match_parse_patch() {
        let text = "diff --git a/n b/n\nindex 1..2 100644\n--- a/n\n+++ b/n\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+b\n@@ -9 +9 @@\n-x\n+y\n";
        let diff = cli::parse_patch(text.as_bytes());
        let t = row_targets(&diff);
        assert_eq!(
            t,
            vec![
                RowTarget::Hunk(0),
                RowTarget::Line(0, 0),
                RowTarget::Line(0, 1),
                RowTarget::Line(0, 2),
                RowTarget::Line(0, 3),
                RowTarget::Hunk(1),
                RowTarget::Line(1, 0),
                RowTarget::Line(1, 1),
            ]
        );
        let p = Patch::parse(text.as_bytes()).unwrap();
        assert_eq!(p.hunks[0].lines[2], "\\ No newline at end of file");
    }
}
