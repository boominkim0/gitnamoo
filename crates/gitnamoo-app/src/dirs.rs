//! Where gitnamoo keeps its settings and caches on each platform.
//!
//! - macOS: `~/Library/Application Support/gitnamoo`, `~/Library/Caches/gitnamoo`
//! - Windows: `%APPDATA%\gitnamoo`, `%LOCALAPPDATA%\gitnamoo\cache`
//! - Linux: `$XDG_CONFIG_HOME/gitnamoo` (`~/.config`), `$XDG_CACHE_HOME/gitnamoo` (`~/.cache`)

use std::path::PathBuf;

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    if cfg!(windows) { env_dir("USERPROFILE").or_else(|| env_dir("HOME")) } else { env_dir("HOME") }
}

/// Settings, recent repositories and the open-tab session.
pub fn data() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else if cfg!(windows) {
        env_dir("APPDATA").or_else(home)?
    } else {
        env_dir("XDG_CONFIG_HOME").or_else(|| home().map(|h| h.join(".config")))?
    };
    Some(base.join("gitnamoo"))
}

/// Files that can be thrown away and fetched again (author photos).
pub fn cache() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(home()?.join("Library/Caches/gitnamoo"))
    } else if cfg!(windows) {
        Some(env_dir("LOCALAPPDATA").or_else(home)?.join("gitnamoo").join("cache"))
    } else {
        Some(env_dir("XDG_CACHE_HOME").or_else(|| home().map(|h| h.join(".cache")))?.join("gitnamoo"))
    }
}
