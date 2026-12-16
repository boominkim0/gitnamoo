//! Interactive rebase ("커밋 정리") without an editor.
//!
//! The app shows the commits, the user picks an action per commit and the
//! order; [`build_todo`] turns that into a rebase todo list, and [`run`]
//! hands it to `git rebase -i` through `GIT_SEQUENCE_EDITOR` (a `cp` of the
//! prepared file). New messages are applied with `exec git commit --amend -F
//! <file>` lines, so no editor ever opens (`GIT_EDITOR` is set to `true` as a
//! safety net).

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use gix::ObjectId;

use crate::history::{git, run};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Keep as is (`pick`).
    Pick,
    /// Merge into the commit before it, keeping both messages (`squash`).
    Squash,
    /// Merge into the commit before it, dropping this message (`fixup`).
    Fixup,
    /// Keep, with a new message (`reword`).
    Reword,
    /// Leave out (`drop`).
    Drop,
}

impl Step {
    pub const ALL: [Step; 5] = [Step::Pick, Step::Squash, Step::Fixup, Step::Reword, Step::Drop];

    pub fn label(self) -> &'static str {
        match self {
            Step::Pick => "그대로",
            Step::Squash => "합치기",
            Step::Fixup => "메시지 없이 합치기",
            Step::Reword => "메시지 고치기",
            Step::Drop => "빼기",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlanCommit {
    pub id: ObjectId,
    /// Full message.
    pub message: String,
}

impl PlanCommit {
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or("").trim()
    }
}

/// Commits from `from` (inclusive) up to HEAD, oldest first, and the commit
/// the rebase starts on (`from`'s parent; `None` when `from` is the root).
pub fn plan_commits(workdir: &Path, from: ObjectId) -> Result<(Option<ObjectId>, Vec<PlanCommit>)> {
    let f = from.to_string();
    let ancestor = git(workdir).args(["merge-base", "--is-ancestor", &f, "HEAD"]).status()?;
    if !ancestor.success() {
        bail!("이 커밋은 지금 브랜치에 없습니다. 지금 브랜치의 커밋에서 다시 시도하세요.");
    }
    let parents = run(workdir, &["rev-list", "--parents", "-n1", &f])?;
    let parents = String::from_utf8_lossy(&parents);
    let mut fields = parents.split_whitespace().skip(1);
    let base = fields.next().and_then(|p| ObjectId::from_hex(p.as_bytes()).ok());
    if fields.next().is_some() {
        bail!("병합 커밋에서는 커밋 정리를 시작할 수 없습니다.");
    }
    let range = match base {
        Some(b) => format!("{b}..HEAD"),
        None => "HEAD".to_string(),
    };
    let out = run(workdir, &["log", "--reverse", "--format=%H%x1f%P%x1f%B%x1e", &range])?;
    let mut list = Vec::new();
    for rec in String::from_utf8_lossy(&out).split('\x1e') {
        let mut f = rec.trim_start_matches('\n').splitn(3, '\x1f');
        let (Some(hex), Some(ps), Some(msg)) = (f.next(), f.next(), f.next()) else { continue };
        let Ok(id) = ObjectId::from_hex(hex.as_bytes()) else { continue };
        if ps.split_whitespace().count() > 1 {
            bail!(
                "정리할 범위에 병합 커밋({})이 섞여 있어 커밋 정리를 할 수 없습니다. 병합 커밋 이후의 커밋에서 시작하세요.",
                id.to_hex_with_len(7)
            );
        }
        list.push(PlanCommit { id, message: msg.trim_end().to_string() });
    }
    Ok((base, list))
}

/// One line of the plan, in todo order (oldest first).
#[derive(Clone, Debug)]
pub struct PlanItem {
    pub commit: PlanCommit,
    pub step: Step,
    /// New subject (first line) for a `Reword` commit, or for the commit a
    /// squash group is merged into. `None` keeps the old one.
    pub subject: Option<String>,
}

/// The todo list, plus the message files its `exec` lines read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub messages: Vec<String>,
}

/// Turn the plan into todo text. `msg_path(i)` is the shell-quoted path of
/// the file that will hold `messages[i]`.
pub fn build_todo(items: &[PlanItem], msg_path: impl Fn(usize) -> String) -> Result<Todo> {
    if items.iter().all(|i| i.step == Step::Drop) {
        bail!("모든 커밋을 뺄 수는 없습니다. 커밋을 모두 없애려면 리셋을 쓰세요.");
    }
    let mut text = String::new();
    let mut messages = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let base = &items[i];
        i += 1;
        match base.step {
            Step::Drop => {
                text.push_str(&format!("drop {}\n", base.commit.id));
                continue;
            }
            Step::Squash | Step::Fixup => {
                bail!("가장 오래된 커밋은 합칠 이전 커밋이 없습니다 ({}). '그대로'나 '메시지 고치기'로 바꿔 주세요.", base.commit.id.to_hex_with_len(7))
            }
            Step::Pick | Step::Reword => {}
        }
        text.push_str(&format!("pick {}\n", base.commit.id));
        // Following squash/fixup commits (dropped ones in between don't break the group).
        let mut squashed: Vec<&PlanItem> = Vec::new();
        let mut any_squash = false;
        while let Some(next) = items.get(i).filter(|n| matches!(n.step, Step::Squash | Step::Fixup | Step::Drop)) {
            i += 1;
            if next.step == Step::Drop {
                text.push_str(&format!("drop {}\n", next.commit.id));
                continue;
            }
            text.push_str(&format!("fixup {}\n", next.commit.id));
            any_squash |= next.step == Step::Squash;
            squashed.push(next);
        }
        let new_subject = base.subject.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != base.commit.subject());
        let reword = base.step == Step::Reword && new_subject.is_some();
        if !(reword || any_squash || (new_subject.is_some() && !squashed.is_empty())) {
            continue;
        }
        let mut msg = new_subject.unwrap_or(base.commit.subject()).to_string();
        let body = base.commit.message.split_once('\n').map(|(_, b)| b.trim()).unwrap_or("");
        if !body.is_empty() {
            msg.push_str("\n\n");
            msg.push_str(body);
        }
        for s in squashed.iter().filter(|s| s.step == Step::Squash) {
            msg.push_str("\n\n");
            msg.push_str(s.commit.message.trim());
        }
        text.push_str(&format!("exec git commit --amend --allow-empty --no-verify -q -F {}\n", msg_path(messages.len())));
        messages.push(msg + "\n");
    }
    Ok(Todo { text, messages })
}

/// Quote for `sh` (git runs todo `exec` lines and editors through it, also on Windows).
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Run the plan. `base` is from [`plan_commits`] (`None` = from the root).
pub fn run_plan(workdir: &Path, base: Option<ObjectId>, items: &[PlanItem]) -> Result<()> {
    let dirty = run(workdir, &["status", "--porcelain", "--untracked-files=no"])?;
    if !dirty.is_empty() {
        bail!("작업 중인 변경이 있어 커밋 정리를 시작할 수 없습니다. 먼저 커밋하거나 임시저장하세요.");
    }
    let dir = temp_dir()?;
    let path_str = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
    let todo = build_todo(items, |i| sh_quote(&path_str(dir.join(format!("msg-{i}.txt")))))?;
    for (i, m) in todo.messages.iter().enumerate() {
        std::fs::write(dir.join(format!("msg-{i}.txt")), m)?;
    }
    let todo_file = dir.join("todo");
    std::fs::write(&todo_file, &todo.text)?;
    let b = base.map(|b| b.to_string());
    let mut args = vec!["-c", "core.editor=true", "rebase", "-i", "--no-autosquash"];
    match &b {
        Some(b) => args.push(b),
        None => args.push("--root"),
    }
    let out = git(workdir)
        .args(&args)
        .env("GIT_SEQUENCE_EDITOR", format!("cp {}", sh_quote(&path_str(todo_file))))
        .env("GIT_EDITOR", "true")
        .output()?;
    if !out.status.success() {
        // Keep the message files: a rebase stopped on a conflict still needs them.
        let err = String::from_utf8_lossy(&out.stderr);
        let so = String::from_utf8_lossy(&out.stdout);
        bail!("git rebase 실패: {}\n{}", err.trim(), so.trim());
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn temp_dir() -> Result<PathBuf> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("gitnamoo-rebase-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: u8, msg: &str) -> PlanCommit {
        let hex = format!("{n:02x}").repeat(20);
        PlanCommit { id: ObjectId::from_hex(hex.as_bytes()).unwrap(), message: msg.to_string() }
    }

    fn item(n: u8, msg: &str, step: Step, subject: Option<&str>) -> PlanItem {
        PlanItem { commit: c(n, msg), step, subject: subject.map(str::to_string) }
    }

    fn ids(n: u8) -> String {
        format!("{n:02x}").repeat(20)
    }

    #[test]
    fn plain_picks_and_drop() {
        let t = build_todo(&[item(1, "a", Step::Pick, None), item(2, "b", Step::Drop, None), item(3, "c", Step::Pick, None)], |i| format!("M{i}")).unwrap();
        assert_eq!(t.text, format!("pick {}\ndrop {}\npick {}\n", ids(1), ids(2), ids(3)));
        assert!(t.messages.is_empty());
    }

    #[test]
    fn reword_writes_message() {
        let t = build_todo(&[item(1, "old\n\nbody text", Step::Reword, Some("new"))], |i| format!("M{i}")).unwrap();
        assert_eq!(t.text, format!("pick {}\nexec git commit --amend --allow-empty --no-verify -q -F M0\n", ids(1)));
        assert_eq!(t.messages, vec!["new\n\nbody text\n".to_string()]);
        // Unchanged subject: nothing to amend.
        let t = build_todo(&[item(1, "old", Step::Reword, Some("old"))], |i| format!("M{i}")).unwrap();
        assert_eq!(t.text, format!("pick {}\n", ids(1)));
    }

    #[test]
    fn squash_and_fixup_group() {
        let items = [
            item(1, "base", Step::Pick, None),
            item(2, "second\n\nmore", Step::Squash, None),
            item(3, "typo", Step::Fixup, None),
            item(4, "next", Step::Pick, None),
        ];
        let t = build_todo(&items, |i| format!("M{i}")).unwrap();
        assert_eq!(
            t.text,
            format!(
                "pick {}\nfixup {}\nfixup {}\nexec git commit --amend --allow-empty --no-verify -q -F M0\npick {}\n",
                ids(1),
                ids(2),
                ids(3),
                ids(4)
            )
        );
        assert_eq!(t.messages, vec!["base\n\nsecond\n\nmore\n".to_string()]);
        // Fixup only: git keeps the base message, no exec needed.
        let t = build_todo(&[item(1, "base", Step::Pick, None), item(2, "x", Step::Fixup, None)], |i| format!("M{i}")).unwrap();
        assert_eq!(t.text, format!("pick {}\nfixup {}\n", ids(1), ids(2)));
    }

    #[test]
    fn invalid_plans() {
        assert!(build_todo(&[item(1, "a", Step::Squash, None)], |i| format!("M{i}")).is_err());
        assert!(build_todo(&[item(1, "a", Step::Drop, None), item(2, "b", Step::Fixup, None)], |i| format!("M{i}")).is_err());
        assert!(build_todo(&[item(1, "a", Step::Drop, None)], |i| format!("M{i}")).is_err());
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }
}
