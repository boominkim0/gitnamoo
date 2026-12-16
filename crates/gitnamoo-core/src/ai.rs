//! Run the AI coding tool the user already has (Claude Code, Codex, Gemini, or
//! any command) without a terminal, and the git reads that feed it.
//!
//! The app never stores an API key: each tool uses the login the user set up
//! for it. The prompt goes in on stdin (no argument length limit) and the
//! answer comes back on stdout.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::ai_prompt;
use crate::cli::no_window;

/// How long one AI request may take.
pub const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    Claude,
    Codex,
    Gemini,
    /// A command the user typed: reads the prompt on stdin, answers on stdout.
    Custom,
}

impl Provider {
    pub const ALL: [Provider; 4] = [Provider::Claude, Provider::Codex, Provider::Gemini, Provider::Custom];
    /// Tools that can be found on the computer.
    pub const DETECTABLE: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Gemini];

    /// Stable id used in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::Gemini => "gemini",
            Provider::Custom => "custom",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
            Provider::Gemini => "Gemini",
            Provider::Custom => "직접 명령",
        }
    }

    /// Executable name looked up on PATH.
    pub fn program(self) -> Option<&'static str> {
        match self {
            Provider::Claude => Some("claude"),
            Provider::Codex => Some("codex"),
            Provider::Gemini => Some("gemini"),
            Provider::Custom => None,
        }
    }

    /// How to install the tool, shown when it is not found.
    pub fn install_hint(self) -> &'static str {
        match self {
            Provider::Claude => "npm install -g @anthropic-ai/claude-code",
            Provider::Codex => "npm install -g @openai/codex",
            Provider::Gemini => "npm install -g @google/gemini-cli",
            Provider::Custom => "",
        }
    }
}

/// Which tool to run and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConfig {
    pub provider: Provider,
    /// Model name passed to the tool (empty: the tool's default).
    pub model: String,
    /// Shell command for `Provider::Custom`.
    pub custom: String,
}

/// Arguments for a non-interactive run that reads the prompt from stdin.
/// `last_message` is where Codex writes its final answer (its stdout also
/// carries progress output).
pub fn provider_args(provider: Provider, model: &str, last_message: &Path) -> Vec<String> {
    let model = model.trim();
    let mut a: Vec<String> = Vec::new();
    match provider {
        Provider::Claude => {
            // `claude -p` takes the piped stdin as the prompt.
            a.extend(["-p", "--output-format", "text"].map(String::from));
            if !model.is_empty() {
                a.extend(["--model".to_string(), model.to_string()]);
            }
        }
        Provider::Codex => {
            // `codex exec -` reads the prompt from stdin; read-only sandbox so it cannot edit files.
            a.extend(["exec", "--skip-git-repo-check", "--sandbox", "read-only", "--color", "never"].map(String::from));
            a.push("--output-last-message".into());
            a.push(last_message.display().to_string());
            if !model.is_empty() {
                a.extend(["--model".to_string(), model.to_string()]);
            }
            a.push("-".into());
        }
        Provider::Gemini => {
            // `-p` runs headless; its text is appended to the piped stdin.
            if !model.is_empty() {
                a.extend(["--model".to_string(), model.to_string()]);
            }
            a.extend(["-p".to_string(), "Answer the request above.".to_string()]);
        }
        Provider::Custom => {}
    }
    a
}

/// A cancel switch shared between the UI and a running request.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

// ------------------------------------------------------------ finding tools

fn user_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".to_string())
}

/// Run a short command in the user's login shell and return its stdout.
/// Apps started from the Dock don't get the PATH set up in shell profiles.
#[cfg(not(windows))]
fn login_shell(script: &str, interactive: bool) -> Option<String> {
    let mut c = Command::new(user_shell());
    c.arg(if interactive { "-lic" } else { "-lc" }).arg(script);
    let out = run_process(c, "", Duration::from_secs(10), &Cancel::new()).ok()?;
    Some(out)
}

/// PATH from the user's login shell (cached).
pub fn login_path() -> Option<String> {
    static PATH: OnceLock<Option<String>> = OnceLock::new();
    PATH.get_or_init(|| {
        #[cfg(windows)]
        {
            std::env::var("PATH").ok()
        }
        #[cfg(not(windows))]
        {
            let out = login_shell("printf '\\n__PATH__%s\\n' \"$PATH\"", false)?;
            out.lines().find_map(|l| l.strip_prefix("__PATH__")).map(str::to_string).filter(|p| !p.is_empty())
        }
    })
    .clone()
}

/// Folders where these tools are commonly installed, checked if the shell can't find them.
fn usual_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from) {
        for d in [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin", "bin"] {
            v.push(home.join(d));
        }
        if cfg!(windows) {
            v.push(home.join("AppData/Roaming/npm"));
        }
    }
    if !cfg!(windows) {
        v.push("/opt/homebrew/bin".into());
        v.push("/usr/local/bin".into());
    }
    v
}

fn find_uncached(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut c = Command::new("where");
        c.arg(name);
        if let Ok(out) = run_process(c, "", Duration::from_secs(10), &Cancel::new()) {
            if let Some(p) = out.lines().map(str::trim).find(|l| !l.is_empty()) {
                return Some(PathBuf::from(p));
            }
        }
    }
    #[cfg(not(windows))]
    {
        let script = format!("command -v {name}");
        // Login shell first; then interactive, for tools added to PATH in `.zshrc` (nvm etc.).
        for interactive in [false, true] {
            let out = login_shell(&script, interactive).unwrap_or_default();
            if let Some(p) = out.lines().rev().map(str::trim).find(|l| l.starts_with('/')).map(PathBuf::from)
                && p.is_file()
            {
                return Some(p);
            }
        }
    }
    let exe = if cfg!(windows) { vec![format!("{name}.cmd"), format!("{name}.exe")] } else { vec![name.to_string()] };
    usual_dirs().into_iter().flat_map(|d| exe.iter().map(move |e| d.join(e))).find(|p| p.is_file())
}

/// Full path of an installed program (looked up once, then cached).
pub fn find_program(name: &str) -> Option<PathBuf> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(name).cloned()) {
        return hit;
    }
    let found = find_uncached(name);
    if let Ok(mut c) = cache.lock() {
        c.insert(name.to_string(), found.clone());
    }
    found
}

/// Installed tools, in `Provider::DETECTABLE` order.
pub fn detect() -> Vec<(Provider, Option<PathBuf>)> {
    Provider::DETECTABLE.into_iter().map(|p| (p, p.program().and_then(find_program))).collect()
}

// ------------------------------------------------------------ running

/// Kill a child and everything it started (its own process group on Unix).
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill").arg("-9").arg(format!("-{}", child.id())).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Run `cmd`, writing `input` to its stdin, and return its stdout. Fails on a
/// non-zero exit (with stderr as the message), on `timeout`, or when cancelled.
pub fn run_process(mut cmd: Command, input: &str, timeout: Duration, cancel: &Cancel) -> Result<String> {
    no_window(&mut cmd);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take();
    let input = input.as_bytes().to_vec();
    std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() {
            let _ = s.write_all(&input);
        }
        drop(stdin);
    });
    // Readers report through channels so a leftover grandchild holding a pipe
    // open can't block us after the tool itself has exited.
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = reader(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = reader(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancel.is_cancelled() {
            kill_tree(&mut child);
            bail!("취소했습니다.");
        }
        if start.elapsed() > timeout {
            kill_tree(&mut child);
            bail!("{}초 안에 답이 오지 않아 멈췄습니다.", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let grace = Duration::from_secs(5);
    let stdout = String::from_utf8_lossy(&out.recv_timeout(grace).unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&err.recv_timeout(grace).unwrap_or_default()).into_owned();
    if !status.success() {
        let msg = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        let msg: String = msg.chars().rev().take(1200).collect::<Vec<_>>().into_iter().rev().collect();
        bail!("AI 도구가 실패했습니다 ({}): {}", status.code().map_or("signal".to_string(), |c| c.to_string()), msg);
    }
    Ok(stdout)
}

/// Build the command for `cfg`, run it with `prompt` on stdin, and return the
/// tidied answer. The tool runs in [`scratch_dir`], not in `workdir`: the
/// prompt already carries the git content it needs, and running inside the
/// repository lets the user's own tool hooks drop files (e.g. `.omc/`) there.
pub fn ask(cfg: &AiConfig, workdir: &Path, prompt: &str, cancel: &Cancel) -> Result<String> {
    ask_with_timeout(cfg, workdir, prompt, cancel, TIMEOUT)
}

/// Folder the AI tools run in, created on demand (falls back to the system
/// temporary folder if it can't be made).
pub fn scratch_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("gitnamoo-ai");
    if std::fs::create_dir_all(&dir).is_ok() {
        dir
    } else {
        std::env::temp_dir()
    }
}

pub fn ask_with_timeout(cfg: &AiConfig, _workdir: &Path, prompt: &str, cancel: &Cancel, timeout: Duration) -> Result<String> {
    let last_message = std::env::temp_dir().join(format!("gitnamoo-ai-{}-{}.txt", std::process::id(), unique()));
    let mut cmd = match cfg.provider {
        Provider::Custom => {
            let line = cfg.custom.trim();
            if line.is_empty() {
                bail!("설정에서 AI 도구로 실행할 명령을 입력해 주세요.");
            }
            #[cfg(windows)]
            {
                let mut c = Command::new("cmd");
                c.arg("/C").arg(line);
                c
            }
            #[cfg(not(windows))]
            {
                let mut c = Command::new(user_shell());
                c.arg("-lc").arg(line);
                c
            }
        }
        p => {
            let name = p.program().unwrap_or_default();
            let Some(path) = find_program(name) else {
                bail!("{}을(를) 찾지 못했습니다. 설치하려면 터미널에서 `{}` 를 실행하세요.", p.label(), p.install_hint());
            };
            let mut c = Command::new(&path);
            c.args(provider_args(p, &cfg.model, &last_message));
            // Node-based tools need `node` from the same PATH the shell sees.
            let mut paths: Vec<PathBuf> = path.parent().map(|d| vec![d.to_path_buf()]).unwrap_or_default();
            if let Some(lp) = login_path().or_else(|| std::env::var("PATH").ok()) {
                paths.extend(std::env::split_paths(&lp));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                c.env("PATH", joined);
            }
            c
        }
    };
    cmd.current_dir(scratch_dir()).env("NO_COLOR", "1");
    let res = run_process(cmd, prompt, timeout, cancel);
    let from_file = std::fs::read_to_string(&last_message).ok();
    let _ = std::fs::remove_file(&last_message);
    let out = res?;
    let answer = ai_prompt::clean_output(from_file.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&out));
    if answer.is_empty() {
        bail!("AI 도구가 빈 답을 보냈습니다.");
    }
    Ok(answer)
}

fn unique() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, Ordering::SeqCst)
}

// ------------------------------------------------------------ git reads

fn git_out(workdir: &Path, args: &[&str]) -> Result<String> {
    let mut c = Command::new("git");
    no_window(&mut c);
    let out = c
        .current_dir(workdir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

const DIFF: [&str; 4] = ["--no-color", "--no-ext-diff", "-M", "--patch"];

/// The staged changes (`git diff --cached`).
pub fn staged_diff(workdir: &Path) -> Result<String> {
    let mut args = vec!["diff", "--cached"];
    args.extend(DIFF);
    git_out(workdir, &args)
}

/// Every uncommitted change, staged or not, plus the names of new untracked files.
pub fn all_changes_diff(workdir: &Path) -> Result<String> {
    let has_head = git_out(workdir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
    let mut out = if has_head {
        let mut args = vec!["diff", "HEAD"];
        args.extend(DIFF);
        git_out(workdir, &args)?
    } else {
        let mut args = vec!["diff"];
        args.extend(DIFF);
        format!("{}{}", staged_diff(workdir)?, git_out(workdir, &args)?)
    };
    let untracked = git_out(workdir, &["ls-files", "--others", "--exclude-standard"])?;
    let untracked: Vec<&str> = untracked.lines().filter(|l| !l.is_empty()).collect();
    if !untracked.is_empty() {
        out.push_str("\n# 아직 추적하지 않는 새 파일 (내용 생략):\n");
        for f in untracked.iter().take(200) {
            out.push_str(&format!("#   {f}\n"));
        }
        if untracked.len() > 200 {
            out.push_str(&format!("#   … 외 {}개\n", untracked.len() - 200));
        }
    }
    Ok(out)
}

/// The latest `n` commit messages on HEAD (none in a new repository).
pub fn recent_messages(workdir: &Path, n: usize) -> Vec<String> {
    let count = format!("-n{n}");
    git_out(workdir, &["log", &count, "--no-merges", "--format=%B%x1e"])
        .map(|s| s.split('\x1e').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect())
        .unwrap_or_default()
}

/// Message, file stats and patch of one commit (merges against their first parent).
pub fn commit_diff(workdir: &Path, rev: &str) -> Result<String> {
    let mut args = vec!["show", "--format=fuller", "--stat", "--diff-merges=first-parent"];
    args.extend(DIFF);
    args.push(rev);
    git_out(workdir, &args)
}

/// `git status` in plain English, for explaining an error.
pub fn repo_state(workdir: &Path) -> String {
    git_out(workdir, &["status"]).unwrap_or_else(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_ids_round_trip() {
        for p in Provider::ALL {
            assert_eq!(Provider::from_id(p.id()), Some(p));
        }
        assert_eq!(Provider::from_id("nope"), None);
    }

    #[test]
    fn args_read_stdin_and_pass_model() {
        let f = Path::new("/tmp/out.txt");
        assert_eq!(provider_args(Provider::Claude, "", f), ["-p", "--output-format", "text"]);
        assert_eq!(provider_args(Provider::Claude, " opus ", f)[3..], ["--model", "opus"]);
        let codex = provider_args(Provider::Codex, "gpt-5", f);
        assert_eq!(codex.first().map(String::as_str), Some("exec"));
        assert_eq!(codex.last().map(String::as_str), Some("-"));
        assert!(codex.windows(2).any(|w| w == ["--output-last-message", "/tmp/out.txt"]));
        assert!(codex.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert!(codex.windows(2).any(|w| w == ["--model", "gpt-5"]));
        let gemini = provider_args(Provider::Gemini, "", f);
        assert_eq!(gemini[0], "-p");
        assert!(provider_args(Provider::Custom, "x", f).is_empty());
    }

    #[test]
    fn cancel_flag() {
        let c = Cancel::new();
        let c2 = c.clone();
        assert!(!c.is_cancelled());
        c2.cancel();
        assert!(c.is_cancelled());
    }
}
