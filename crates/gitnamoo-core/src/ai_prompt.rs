//! Pure text helpers for the AI features: shrinking diffs to a size an AI tool
//! accepts, building the prompts, and tidying what the tool answers.

use crate::ai::Provider;
use crate::guide::{self, Guide};

/// Largest diff (in bytes) handed to an AI tool.
pub const MAX_DIFF_BYTES: usize = 60 * 1024;

/// Lines added / removed per file, read from a unified diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

/// Split a `git diff` output into one chunk per file (each starts with `diff --git`).
/// Text before the first file (e.g. `git show`'s commit header) is its own chunk.
fn file_chunks(diff: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = Vec::new();
    let mut offset = 0;
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") || line.starts_with("diff --combined ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    let mut chunks = Vec::new();
    if starts.first().copied() != Some(0) && !diff.is_empty() {
        chunks.push(&diff[..starts.first().copied().unwrap_or(diff.len())]);
    }
    for (i, &s) in starts.iter().enumerate() {
        let e = starts.get(i + 1).copied().unwrap_or(diff.len());
        chunks.push(&diff[s..e]);
    }
    chunks
}

/// Path named by a `diff --git a/x b/y` header (the new side).
fn chunk_path(chunk: &str) -> Option<String> {
    let first = chunk.lines().next()?;
    let rest = first.strip_prefix("diff --git ").or_else(|| first.strip_prefix("diff --cc ")).or_else(|| first.strip_prefix("diff --combined "))?;
    // Prefer the `+++ b/path` line: header paths with spaces are ambiguous.
    for l in chunk.lines().take(8) {
        if let Some(p) = l.strip_prefix("+++ b/") {
            return Some(p.trim_end().to_string());
        }
    }
    match rest.rsplit_once(" b/") {
        Some((_, b)) => Some(b.to_string()),
        None => Some(rest.trim_start_matches("a/").to_string()),
    }
}

/// Per-file line counts of a unified diff.
pub fn diff_stat(diff: &str) -> Vec<FileStat> {
    let mut out = Vec::new();
    for chunk in file_chunks(diff) {
        let Some(path) = chunk_path(chunk) else { continue };
        let mut added = 0;
        let mut removed = 0;
        for l in chunk.lines() {
            if l.starts_with("+++") || l.starts_with("---") {
                continue;
            }
            if l.starts_with('+') {
                added += 1;
            } else if l.starts_with('-') {
                removed += 1;
            }
        }
        out.push(FileStat { path, added, removed });
    }
    out
}

/// Cut `s` to at most `max` bytes on a line boundary (never inside a UTF-8 char).
fn cut_lines(s: &str, max: usize) -> (&str, usize) {
    if s.len() <= max {
        return (s, 0);
    }
    let mut end = 0;
    for line in s.split_inclusive('\n') {
        if end + line.len() > max {
            break;
        }
        end += line.len();
    }
    let kept = &s[..end];
    let dropped = s[end..].lines().count();
    (kept, dropped)
}

/// Keep a diff under `max` bytes. Small diffs are returned unchanged; large ones
/// become a file list with line counts followed by the start of every file's
/// diff, each file getting a fair share of the space.
pub fn shrink_diff(diff: &str, max: usize) -> String {
    if diff.len() <= max {
        return diff.to_string();
    }
    let stats = diff_stat(diff);
    let mut out = String::new();
    out.push_str(&format!("[diff가 너무 커서 줄였습니다: 원래 {}KB, 파일 {}개]\n", diff.len() / 1024, stats.len()));
    out.push_str("변경된 파일 (+추가/-삭제 줄 수):\n");
    for s in &stats {
        out.push_str(&format!("  {} (+{}/-{})\n", s.path, s.added, s.removed));
    }
    out.push('\n');
    // The file list itself may be huge; never let it eat the whole budget.
    if out.len() > max / 2 {
        let (kept, _) = cut_lines(&out, max / 2);
        out = format!("{kept}  …\n\n");
    }

    let chunks = file_chunks(diff);
    let mut left = chunks.len();
    for chunk in chunks {
        let budget = max.saturating_sub(out.len()) / left.max(1);
        left -= 1;
        let (kept, dropped) = cut_lines(chunk, budget);
        out.push_str(kept);
        if dropped > 0 {
            if !kept.is_empty() && !kept.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("… ({dropped}줄 생략)\n"));
        }
    }
    out
}

/// Prompt for writing a commit message from the staged diff, in the style of
/// the repository's recent messages.
pub fn commit_message_prompt(diff: &str, recent: &[String]) -> String {
    let mut p = String::new();
    p.push_str(
        "You write git commit messages. Read the staged changes below and write ONE commit message for them.\n\
         Rules:\n\
         - Follow the style of this repository's recent commit messages shown below: the same language \
         (Korean or English), the same prefix convention (e.g. `feat:`, `fix(scope):`, or none), tone and length. \
         If there are no recent messages, write it in Korean.\n\
         - First line: a summary of at most 72 characters, no trailing period.\n\
         - If the change needs explaining, add a blank line and a short body (wrap at 72 characters). \
         Otherwise give only the summary line.\n\
         - Output only the commit message itself. No code fences, no quotes, no explanations before or after.\n\n",
    );
    let recent: Vec<&String> = recent.iter().filter(|m| !m.trim().is_empty()).collect();
    if recent.is_empty() {
        p.push_str("Recent commit messages: (none)\n\n");
    } else {
        p.push_str("Recent commit messages (newest first, separated by ---):\n");
        for m in recent {
            p.push_str(m.trim());
            p.push_str("\n---\n");
        }
        p.push('\n');
    }
    p.push_str("Staged changes (git diff --cached):\n");
    p.push_str(&shrink_diff(diff, MAX_DIFF_BYTES));
    p
}

/// Prompt for a short Korean summary of a change. `what` says what the diff is
/// (e.g. "커밋 abc1234" or "아직 커밋하지 않은 변경 사항").
pub fn summary_prompt(what: &str, diff: &str) -> String {
    format!(
        "다음은 git 저장소의 {what}입니다. 이 변경이 무엇을 하는지 한국어로 3~6줄로 요약해 주세요.\n\
         - 각 줄은 \"- \"로 시작하는 짧은 문장으로 씁니다.\n\
         - 파일 이름을 나열하기보다 무엇이 왜 바뀌었는지를 설명합니다.\n\
         - 위험해 보이는 부분(지운 코드, 설정 변경, 빠진 테스트 등)이 있으면 마지막 줄에 짚어 줍니다.\n\
         - 요약만 출력하고 앞뒤 인사말이나 코드 블록은 넣지 않습니다.\n\n\
         {}",
        shrink_diff(diff, MAX_DIFF_BYTES)
    )
}

/// Prompt asking why a git operation failed and how to fix it. The answer is
/// shown to the user; nothing is run automatically.
pub fn error_prompt(op: &str, command: &str, log: &str, state: &str) -> String {
    format!(
        "Git 클라이언트에서 '{op}' 작업이 실패했습니다. 원인과 해결 방법을 한국어로 설명해 주세요.\n\
         - 먼저 원인을 1~2문장으로 쉽게 설명합니다.\n\
         - 그다음 해결 단계를 번호를 붙여 적습니다. 필요한 git 명령은 그대로 적되, 데이터를 잃을 수 있는 명령(reset --hard, push --force, clean 등)에는 위험하다고 표시합니다.\n\
         - 사용자가 직접 실행할 것이므로 명령을 실행하지 말고 설명만 합니다.\n\
         - 전체 15줄 이내로 씁니다.\n\n\
         실행한 명령: {command}\n\n\
         Git 오류 출력:\n{}\n\n\
         지금 저장소 상태 (git status):\n{}",
        tail(log, 6000),
        tail(state, 4000)
    )
}

/// The last `max` bytes of `s` (git puts the useful part of an error last).
fn tail(s: &str, max: usize) -> &str {
    let s = s.trim();
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

/// The git command behind a user-facing operation name (as passed to `guide::explain`).
pub fn command_for_op(op: &str) -> String {
    match op {
        "최신화" => "git fetch --all --prune",
        "받기" => "git pull",
        "올리기" => "git push",
        "임시저장" => "git stash push --include-untracked",
        "커밋" => "git commit",
        "준비" => "git add / git restore --staged",
        "병합" => "git merge",
        "리베이스" => "git rebase",
        "체리픽" => "git cherry-pick",
        "되돌리기" => "git revert",
        "리셋" => "git reset",
        "전환" => "git switch",
        _ => return format!("({op})"),
    }
    .to_string()
}

/// True when `guide::explain` had no specific explanation for this error and
/// fell back to its generic guidance.
pub fn is_unknown_error(op: &str, g: &Guide) -> bool {
    let generic = guide::explain(op, "");
    !g.info && g.title == generic.title && g.cause == generic.cause
}

/// Tidy an AI tool's answer: trim, drop a surrounding code fence or quotes,
/// and a leading "Commit message:" style label.
pub fn clean_output(s: &str) -> String {
    let mut t = s.trim().to_string();
    // ```lang\n...\n```
    if t.starts_with("```") && t.ends_with("```") && t.len() >= 6 {
        let inner = &t[3..t.len() - 3];
        let inner = match inner.split_once('\n') {
            Some((first, rest)) if !first.trim().contains(' ') => rest,
            _ => inner,
        };
        t = inner.trim().to_string();
    }
    if let Some((first, rest)) = t.split_once('\n') {
        let label = first.trim().trim_end_matches(':').trim().to_lowercase();
        if matches!(label.as_str(), "commit message" | "커밋 메시지" | "message" | "메시지") {
            t = rest.trim().to_string();
        }
    }
    for (open, close) in [("\"", "\""), ("'", "'"), ("`", "`"), ("\u{201c}", "\u{201d}"), ("\u{2018}", "\u{2019}")] {
        if t.len() >= open.len() + close.len() && t.starts_with(open) && t.ends_with(close) {
            let inner = &t[open.len()..t.len() - close.len()];
            // Only when the quotes wrap the whole answer, not two quoted words.
            if !inner.contains(open) && !inner.contains(close) {
                t = inner.trim().to_string();
            }
            break;
        }
    }
    t
}

/// Split a commit message into its summary line and body (blank lines between dropped).
pub fn split_message(message: &str) -> (String, String) {
    let message = message.trim();
    match message.split_once('\n') {
        Some((title, body)) => (title.trim().to_string(), body.trim().to_string()),
        None => (message.to_string(), String::new()),
    }
}

/// Turn an AI tool failure (`raw`, the error text from [`crate::ai::ask`])
/// into a Korean message that says what to do: log in, install the tool, or
/// try again later. Anything else keeps the usual wording plus the first line
/// of what the tool printed.
pub fn friendly_error(provider: Provider, raw: &str) -> String {
    const FAILED: &str = "AI 도구가 실패했습니다";
    let raw = raw.trim();
    // Already-friendly messages from the runner: cancel, not-found, empty answer.
    if !raw.starts_with(FAILED) && !raw.contains("답이 오지 않아") {
        return raw.to_string();
    }
    if raw.contains("답이 오지 않아") {
        return format!(
            "AI 도구가 제한 시간 안에 답하지 않아 멈췄습니다. 바뀐 내용이 크면 시간이 오래 걸릴 수 있습니다. 잠시 뒤 다시 시도하세요. ({})",
            raw
        );
    }
    // Text the tool printed, after "AI 도구가 실패했습니다 (code): ".
    let detail = raw.split_once("): ").map_or("", |(_, d)| d);
    let lower = detail.to_lowercase();
    let login_words = ["not logged in", "/login", "please login", "please log in", "log in again", "unauthorized", "unauthenticated", "authentication", "not authenticated", "invalid api key", "api key", "api_key", "auth method", "auth login", "codex login", "401"];
    if login_words.iter().any(|w| lower.contains(w)) {
        return match provider {
            Provider::Claude => "Claude Code에 로그인되어 있지 않습니다. 터미널에서 `claude` 를 실행해 /login 으로 로그인한 뒤 다시 시도하세요.".into(),
            Provider::Codex => "Codex에 로그인되어 있지 않습니다. 터미널에서 `codex login` 을 실행해 로그인한 뒤 다시 시도하세요.".into(),
            Provider::Gemini => "Gemini에 로그인되어 있지 않습니다. 터미널에서 `gemini` 를 실행해 로그인한 뒤 다시 시도하세요.".into(),
            Provider::Custom => "AI 도구에 로그인되어 있지 않습니다. 터미널에서 그 도구에 로그인한 뒤 다시 시도하세요.".into(),
        };
    }
    let not_found = ["command not found", "not recognized as an internal", "no such file or directory", "(127)"];
    if not_found.iter().any(|w| lower.contains(w) || raw.contains(w)) {
        return match provider {
            Provider::Custom => "설정에 입력한 AI 명령을 찾지 못했습니다. 명령이 설치되어 있는지, 이름이 맞는지 확인하세요.".into(),
            p => format!("{}을(를) 찾지 못했습니다. 설치하려면 터미널에서 `{}` 를 실행하세요.", p.label(), p.install_hint()),
        };
    }
    let first = detail.lines().map(str::trim).find(|l| !l.is_empty());
    match first {
        Some(line) => format!("{FAILED}: {line}"),
        None => format!("{FAILED}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_diff(path: &str, lines: usize) -> String {
        let mut s = format!("diff --git a/{path} b/{path}\nindex 111..222 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,{lines} @@\n-old\n");
        for i in 0..lines {
            s.push_str(&format!("+line {i} of {path}\n"));
        }
        s
    }

    #[test]
    fn stat_counts_lines_per_file() {
        let d = format!("{}{}", file_diff("a.rs", 3), file_diff("dir/b c.txt", 1));
        let st = diff_stat(&d);
        assert_eq!(st.len(), 2);
        assert_eq!(st[0], FileStat { path: "a.rs".into(), added: 3, removed: 1 });
        assert_eq!(st[1].path, "dir/b c.txt");
        assert_eq!(st[1].added, 1);
    }

    #[test]
    fn small_diff_is_unchanged() {
        let d = file_diff("a.rs", 5);
        assert_eq!(shrink_diff(&d, 10_000), d);
    }

    #[test]
    fn large_diff_keeps_every_file_and_the_limit() {
        let d = format!("{}{}{}", file_diff("big.rs", 5000), file_diff("small.rs", 2), file_diff("한글.md", 3000));
        let max = 8 * 1024;
        let s = shrink_diff(&d, max);
        assert!(s.len() <= max + 200, "len {} over budget", s.len());
        assert!(s.contains("big.rs (+5000/-1)"));
        assert!(s.contains("diff --git a/small.rs b/small.rs"));
        assert!(s.contains("+line 1 of small.rs"), "small file kept whole");
        assert!(s.contains("diff --git a/한글.md"));
        assert!(s.contains("줄 생략"));
    }

    #[test]
    fn header_before_first_file_is_kept() {
        let d = format!("commit abc\nAuthor: T\n\n    msg\n\n{}", file_diff("a.rs", 1));
        let s = shrink_diff(&d, 10_000);
        assert!(s.starts_with("commit abc"));
        assert_eq!(diff_stat(&d).len(), 1);
    }

    #[test]
    fn prompts_include_inputs() {
        let d = file_diff("a.rs", 1);
        let p = commit_message_prompt(&d, &["feat: 로그인 추가".into(), "".into()]);
        assert!(p.contains("feat: 로그인 추가\n---"));
        assert!(p.contains("+line 0 of a.rs"));
        assert!(commit_message_prompt(&d, &[]).contains("(none)"));
        let s = summary_prompt("커밋 abc1234", &d);
        assert!(s.contains("커밋 abc1234") && s.contains("3~6줄"));
        let e = error_prompt("받기", &command_for_op("받기"), "fatal: weird", "On branch main");
        assert!(e.contains("git pull") && e.contains("fatal: weird") && e.contains("On branch main"));
        assert_eq!(command_for_op("모르는 작업"), "(모르는 작업)");
    }

    #[test]
    fn unknown_errors_are_detected() {
        assert!(is_unknown_error("올리기", &guide::explain("올리기", "something odd")));
        assert!(!is_unknown_error("받기", &guide::explain("받기", "fatal: Not possible to fast-forward, aborting.")));
        assert!(!is_unknown_error("임시저장", &guide::explain("임시저장", "No local changes to save")));
    }

    #[test]
    fn clean_output_strips_wrapping() {
        assert_eq!(clean_output("  fix: typo \n"), "fix: typo");
        assert_eq!(clean_output("```\nfix: typo\n\nbody\n```"), "fix: typo\n\nbody");
        assert_eq!(clean_output("```text\nfeat: x\n```"), "feat: x");
        assert_eq!(clean_output("\"feat: 따옴표\""), "feat: 따옴표");
        assert_eq!(clean_output("\u{201c}feat: x\u{201d}"), "feat: x");
        assert_eq!(clean_output("Commit message:\nfeat: x"), "feat: x");
        // Quotes inside the message are left alone.
        assert_eq!(clean_output("\"a\" and \"b\""), "\"a\" and \"b\"");
    }

    #[test]
    fn split_message_parts() {
        assert_eq!(split_message("title"), ("title".into(), String::new()));
        assert_eq!(split_message("title\n\nline 1\nline 2\n"), ("title".into(), "line 1\nline 2".into()));
    }

    #[test]
    fn friendly_errors() {
        let raw = "AI 도구가 실패했습니다 (1): Not logged in · Please run /login";
        let m = friendly_error(Provider::Claude, raw);
        assert!(m.starts_with("Claude Code에 로그인되어 있지 않습니다") && m.contains("`claude`") && m.contains("/login"), "{m}");
        let m = friendly_error(Provider::Codex, "AI 도구가 실패했습니다 (1): Error: Not authenticated. Run codex login");
        assert!(m.starts_with("Codex에 로그인") && m.contains("codex login"), "{m}");
        let m = friendly_error(Provider::Gemini, "AI 도구가 실패했습니다 (41): Please set an Auth method or GEMINI_API_KEY");
        assert!(m.starts_with("Gemini에 로그인"), "{m}");

        let m = friendly_error(Provider::Custom, "AI 도구가 실패했습니다 (127): sh: mytool: command not found");
        assert!(m.contains("명령을 찾지 못했습니다"), "{m}");
        let m = friendly_error(Provider::Claude, "AI 도구가 실패했습니다 (127): env: node: No such file or directory");
        assert!(m.contains("npm install -g @anthropic-ai/claude-code"), "{m}");

        let m = friendly_error(Provider::Claude, "180초 안에 답이 오지 않아 멈췄습니다.");
        assert!(m.contains("잠시 뒤 다시 시도하세요"), "{m}");

        let m = friendly_error(Provider::Claude, "AI 도구가 실패했습니다 (2): \n  boom happened\nstack line\n");
        assert_eq!(m, "AI 도구가 실패했습니다: boom happened");
        assert_eq!(friendly_error(Provider::Claude, "AI 도구가 실패했습니다 (2): "), "AI 도구가 실패했습니다.");
        // Messages that are already friendly stay as they are.
        assert_eq!(friendly_error(Provider::Claude, "취소했습니다."), "취소했습니다.");
        assert_eq!(friendly_error(Provider::Claude, "AI 도구가 빈 답을 보냈습니다."), "AI 도구가 빈 답을 보냈습니다.");
    }
}
