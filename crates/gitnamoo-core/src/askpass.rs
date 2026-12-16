//! Asking for passwords, tokens and SSH key passphrases on git's behalf.
//!
//! git runs without a terminal, so it cannot ask on stdin. Instead every git
//! process gets `GIT_ASKPASS` / `SSH_ASKPASS` pointing at the gitnamoo binary
//! itself, plus `GITNAMOO_ASKPASS=1`. When git (or ssh) runs that binary with
//! the prompt as its only argument, `main` calls [`run_if_requested`] first:
//! it shows a small system dialog, prints the answer on stdout and exits.
//! Cancelling exits with code 1, so git fails with its usual "could not read
//! Username/Password" error, which `guide` explains in Korean.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Marks a process started by git as an askpass request.
pub const ENV: &str = "GITNAMOO_ASKPASS";

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Remember the program git should run to ask (the app's own executable).
/// Until this is called, git runs exactly as before.
pub fn set_program(path: PathBuf) {
    let _ = PROGRAM.set(path);
}

/// Point git and ssh at the askpass program. Values the user already set in
/// the environment are kept.
pub(crate) fn apply(c: &mut Command) {
    let Some(p) = PROGRAM.get() else { return };
    c.env(ENV, "1");
    if std::env::var_os("GIT_ASKPASS").is_none() {
        c.env("GIT_ASKPASS", p);
    }
    if std::env::var_os("SSH_ASKPASS").is_none() {
        c.env("SSH_ASKPASS", p);
        // Use askpass even without $DISPLAY (OpenSSH 8.4+).
        c.env("SSH_ASKPASS_REQUIRE", "force");
    }
}

/// If this process was started to answer a prompt (`--askpass <prompt>`, or by
/// git with [`ENV`] set), ask and return the exit code. `None` = normal start.
pub fn run_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let prompt = if args.first().map(String::as_str) == Some("--askpass") {
        args.get(1).cloned().unwrap_or_default()
    } else if std::env::var(ENV).as_deref() == Ok("1") && args.len() == 1 {
        args[0].clone()
    } else {
        return None;
    };
    match ask(&describe(&prompt)) {
        Some(answer) => {
            println!("{answer}");
            Some(0)
        }
        None => Some(1),
    }
}

/// What to show for one prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub message: String,
    /// Mask the typed text (passwords, tokens, passphrases).
    pub hidden: bool,
}

/// Turn git's / ssh's English prompt into a Korean message (the original is
/// kept below it so nothing is lost).
pub fn describe(prompt: &str) -> Ask {
    let original = prompt.trim();
    let lower = original.to_lowercase();
    let quoted = original.split('\'').nth(1).filter(|s| !s.is_empty());
    let (head, hidden) = if lower.contains("continue connecting") {
        ("처음 연결하는 서버입니다. 서버 지문이 맞으면 yes 를 입력하세요.".to_string(), false)
    } else if lower.contains("passphrase") {
        (format!("SSH 키 암호를 입력하세요.{}", quoted.map(|q| format!("\n키: {q}")).unwrap_or_default()), true)
    } else if lower.starts_with("username") {
        (format!("{} 사용자 이름을 입력하세요.", quoted.unwrap_or("원격 저장소")), false)
    } else if lower.contains("password") || lower.contains("token") {
        (
            format!(
                "{} 비밀번호를 입력하세요. GitHub 는 비밀번호 대신 개인 액세스 토큰을 입력합니다.",
                quoted.unwrap_or("원격 저장소")
            ),
            true,
        )
    } else {
        ("Git 이 입력을 요청합니다.".to_string(), lower.contains("pass"))
    };
    Ask { message: format!("{head}\n\n{original}"), hidden }
}

/// Show a native dialog. `None` when cancelled or no dialog could be shown.
pub fn ask(a: &Ask) -> Option<String> {
    let out = dialog_command(a).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    Some(text.trim_end_matches(['\n', '\r']).to_string())
}

#[cfg(target_os = "macos")]
fn dialog_command(a: &Ask) -> Command {
    let hidden = if a.hidden { " with hidden answer" } else { "" };
    let mut c = Command::new("osascript");
    c.args([
        "-e",
        "on run argv",
        "-e",
        &format!(
            "display dialog (item 1 of argv) with title \"gitnamoo\" default answer \"\" buttons {{\"취소\", \"확인\"}} default button \"확인\" cancel button \"취소\"{hidden}"
        ),
        "-e",
        "return text returned of result",
        "-e",
        "end run",
        &a.message,
    ]);
    c
}

#[cfg(windows)]
fn dialog_command(a: &Ask) -> Command {
    const SCRIPT: &str = r#"
Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form
$f.Text = 'gitnamoo'; $f.Width = 460; $f.Height = 230; $f.StartPosition = 'CenterScreen'
$f.TopMost = $true; $f.FormBorderStyle = 'FixedDialog'; $f.MaximizeBox = $false; $f.MinimizeBox = $false
$l = New-Object Windows.Forms.Label
$l.Text = $env:GITNAMOO_PROMPT; $l.Left = 12; $l.Top = 12; $l.Width = 420; $l.Height = 90
$t = New-Object Windows.Forms.TextBox
$t.Left = 12; $t.Top = 108; $t.Width = 420
if ($env:GITNAMOO_HIDDEN -eq '1') { $t.UseSystemPasswordChar = $true }
$ok = New-Object Windows.Forms.Button
$ok.Text = $env:GITNAMOO_OK; $ok.Left = 256; $ok.Top = 145; $ok.DialogResult = 'OK'
$c = New-Object Windows.Forms.Button
$c.Text = $env:GITNAMOO_CANCEL; $c.Left = 346; $c.Top = 145; $c.DialogResult = 'Cancel'
$f.Controls.AddRange(@($l, $t, $ok, $c)); $f.AcceptButton = $ok; $f.CancelButton = $c
if ($f.ShowDialog() -eq 'OK') { [Console]::OutputEncoding = [Text.Encoding]::UTF8; [Console]::Out.Write($t.Text); exit 0 } else { exit 1 }
"#;
    let mut c = Command::new("powershell.exe");
    crate::cli::no_window(&mut c);
    c.args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("GITNAMOO_PROMPT", &a.message)
        .env("GITNAMOO_HIDDEN", if a.hidden { "1" } else { "0" })
        .env("GITNAMOO_OK", "확인")
        .env("GITNAMOO_CANCEL", "취소");
    c
}

#[cfg(not(any(target_os = "macos", windows)))]
fn dialog_command(a: &Ask) -> Command {
    let mut c = Command::new("zenity");
    c.args(["--entry", "--title", "gitnamoo", "--text", &a.message]);
    if a.hidden {
        c.arg("--hide-text");
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_prompts() {
        let u = describe("Username for 'https://github.com': ");
        assert!(!u.hidden);
        assert!(u.message.starts_with("https://github.com 사용자 이름"));
        assert!(u.message.ends_with("Username for 'https://github.com':"));

        let p = describe("Password for 'https://me@github.com': ");
        assert!(p.hidden);
        assert!(p.message.contains("https://me@github.com 비밀번호"));

        let k = describe("Enter passphrase for key '/Users/me/.ssh/id_ed25519': ");
        assert!(k.hidden);
        assert!(k.message.contains("SSH 키 암호"));
        assert!(k.message.contains("/Users/me/.ssh/id_ed25519"));

        let h = describe("The authenticity of host 'github.com' can't be established.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ");
        assert!(!h.hidden);
        assert!(h.message.contains("yes"));

        assert!(!describe("Something else?").hidden);
    }

    #[test]
    fn apply_sets_env_only_after_set_program() {
        // Before set_program nothing is added (other tests share the process,
        // so only check the effect after setting it).
        set_program(PathBuf::from("/bin/echo"));
        let mut c = Command::new("git");
        apply(&mut c);
        let envs: Vec<_> = c.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        assert!(envs.contains(&(ENV.to_string(), Some("1".to_string()))));
        if std::env::var_os("GIT_ASKPASS").is_none() {
            assert!(envs.iter().any(|(k, v)| k == "GIT_ASKPASS" && v.as_deref() == Some("/bin/echo")));
        }
    }
}
