//! Long network operations (fetch, pull, push) with progress and cancel.
//!
//! git is run with `--progress`, its stderr is read as it arrives and split on
//! `\r`/`\n`, and lines such as `Receiving objects:  45% (450/1000)` are turned
//! into [`Progress`] values. The operation can be cancelled at any time, and
//! stops by itself when git prints nothing for [`Watch::idle`].

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

/// Error text when the user pressed cancel.
pub const CANCELLED: &str = "작업을 취소했습니다";
/// Error text when git printed nothing for too long.
pub const STALLED: &str = "원격 저장소가 오랫동안 응답하지 않아 작업을 멈췄습니다";
/// Default time without any output before giving up.
pub const DEFAULT_IDLE: Duration = Duration::from_secs(180);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// git's phase name, e.g. "Writing objects".
    pub phase: String,
    pub percent: u8,
}

/// How to watch one operation.
pub struct Watch {
    pub cancel: Arc<AtomicBool>,
    pub idle: Duration,
    pub on_progress: Box<dyn Fn(Progress) + Send + Sync>,
}

impl Watch {
    /// No progress reporting, never cancelled, default idle limit.
    pub fn quiet() -> Self {
        Self { cancel: Arc::default(), idle: DEFAULT_IDLE, on_progress: Box::new(|_| {}) }
    }
}

/// Whether `err` came from the user cancelling.
pub fn is_cancelled(err: &anyhow::Error) -> bool {
    err.to_string() == CANCELLED
}

/// `remote: Compressing objects:  45% (9/20)` → ("Compressing objects", 45).
pub fn parse_line(line: &str) -> Option<Progress> {
    let line = line.trim();
    let line = line.strip_prefix("remote:").map(str::trim_start).unwrap_or(line);
    let (phase, rest) = line.split_once(':')?;
    if ["hint", "error", "fatal", "warning"].contains(&phase.trim()) {
        return None;
    }
    let pct = rest.find('%')?;
    let digits = rest[..pct].trim();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let percent = digits.parse::<u32>().ok()?.min(100) as u8;
    Some(Progress { phase: phase.trim().to_string(), percent })
}

/// Run `git <args>` in `workdir`, reporting progress. Non-progress lines are
/// collected and returned as the error message when git fails.
pub fn run(workdir: &Path, args: &[&str], watch: &Watch) -> Result<()> {
    let mut cmd = crate::cli::git(workdir);
    cmd.args(args).stdout(Stdio::null()).stderr(Stdio::piped());
    // Own process group, so cancelling also stops ssh / git-remote-https.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            let n = match stderr.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            for &b in &buf[..n] {
                if b == b'\r' || b == b'\n' {
                    if tx.send(String::from_utf8_lossy(&pending).into_owned()).is_err() {
                        return;
                    }
                    pending.clear();
                } else {
                    pending.push(b);
                }
            }
        }
        if !pending.is_empty() {
            let _ = tx.send(String::from_utf8_lossy(&pending).into_owned());
        }
    });

    let mut log = String::new();
    let mut last_output = Instant::now();
    let mut last_percent: Option<(String, u8)> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(line) => {
                last_output = Instant::now();
                if let Some(p) = parse_line(&line) {
                    let key = (p.phase.clone(), p.percent);
                    if last_percent.as_ref() != Some(&key) {
                        last_percent = Some(key);
                        (watch.on_progress)(p);
                    }
                } else if !line.trim().is_empty() {
                    log.push_str(&line);
                    log.push('\n');
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if watch.cancel.load(Ordering::Relaxed) {
            stop(&mut child);
            bail!(CANCELLED);
        }
        if last_output.elapsed() >= watch.idle {
            stop(&mut child);
            bail!("{STALLED} ({}초 동안 응답 없음)", watch.idle.as_secs());
        }
    }
    let status = child.wait()?;
    if watch.cancel.load(Ordering::Relaxed) && !status.success() {
        bail!(CANCELLED);
    }
    if !status.success() {
        bail!("git {} 실패: {}", args.first().unwrap_or(&""), log.trim());
    }
    Ok(())
}

/// Stop git and everything it started.
fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill").args(["-TERM", &format!("-{}", child.id())]).status();
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("taskkill");
        crate::cli::no_window(&mut c);
        let _ = c.args(["/T", "/F", "/PID", &child.id().to_string()]).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_progress_lines() {
        assert_eq!(
            parse_line("Receiving objects:  45% (450/1000), 1.20 MiB | 2.00 MiB/s"),
            Some(Progress { phase: "Receiving objects".into(), percent: 45 })
        );
        assert_eq!(parse_line("remote: Compressing objects: 100% (9/9), done.").unwrap().percent, 100);
        assert_eq!(parse_line("Writing objects:   3% (1/30)").unwrap().phase, "Writing objects");
        assert_eq!(parse_line("To github.com:me/repo.git"), None);
        assert_eq!(parse_line(" ! [rejected]        main -> main (fetch first)"), None);
        assert_eq!(parse_line("hint: 50% of something"), None);
    }
}
