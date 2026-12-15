//! Recently opened repositories, open-tab session, and repository discovery.
//!
//! Stored as plain text under `~/Library/Application Support/gitnamoo/`.

use std::fs;
use std::path::{Path, PathBuf};

const MAX_RECENT: usize = 20;

fn dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/gitnamoo"))
}

fn read_lines(name: &str) -> Vec<String> {
    dir()
        .and_then(|d| fs::read_to_string(d.join(name)).ok())
        .map(|s| s.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

fn write_lines(name: &str, lines: &[String]) {
    let Some(d) = dir() else { return };
    if fs::create_dir_all(&d).is_ok() {
        let _ = fs::write(d.join(name), lines.join("\n"));
    }
}

/// Recently opened repositories, newest first, skipping ones that no longer exist.
pub fn list() -> Vec<PathBuf> {
    read_lines("recent.txt").into_iter().map(PathBuf::from).filter(|p| p.exists()).collect()
}

pub fn remember(path: &Path) {
    let p = path.to_string_lossy().into_owned();
    let mut lines = read_lines("recent.txt");
    lines.retain(|l| *l != p);
    lines.insert(0, p);
    lines.truncate(MAX_RECENT);
    write_lines("recent.txt", &lines);
}

/// Open tabs: one path per line; the active tab is prefixed with `*`.
pub fn save_session(paths: &[PathBuf], active: Option<usize>) {
    let lines: Vec<String> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| format!("{}{}", if Some(i) == active { "*" } else { "" }, p.display()))
        .collect();
    write_lines("session.txt", &lines);
}

pub fn load_session() -> (Vec<PathBuf>, usize) {
    let mut active = 0;
    let mut paths = Vec::new();
    for l in read_lines("session.txt") {
        let (is_active, p) = match l.strip_prefix('*') {
            Some(rest) => (true, rest.to_string()),
            None => (false, l),
        };
        let p = PathBuf::from(p);
        if p.exists() {
            if is_active {
                active = paths.len();
            }
            paths.push(p);
        }
    }
    (paths, active)
}

/// Folders whose repositories are listed on the new-tab screen.
/// Defaults to `~/workspace` and `~/src` (those that exist).
pub fn work_folders() -> Vec<PathBuf> {
    if let Some(v) = load_layout().get("work_folders") {
        return v.split('|').filter(|p| !p.is_empty()).map(PathBuf::from).collect();
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Vec::new() };
    ["workspace", "src"].iter().map(|d| home.join(d)).filter(|p| p.is_dir()).collect()
}

pub fn set_work_folders(folders: &[PathBuf]) {
    let v: Vec<String> = folders.iter().map(|p| p.display().to_string()).collect();
    save_layout(&[("work_folders", v.join("|"))]);
}

/// Git repositories in `folder`: the folder itself if it is one, plus its
/// direct children that are repositories. Sorted by name.
pub fn scan(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if folder.join(".git").exists() {
        out.push(folder.to_path_buf());
    }
    if let Ok(entries) = fs::read_dir(folder) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() && p.join(".git").exists() {
                out.push(p);
            }
        }
    }
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out
}

/// UI layout values (`key=value` lines) shared by all tabs.
pub fn load_layout() -> std::collections::HashMap<String, String> {
    read_lines("layout.txt")
        .into_iter()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

/// Merge `values` into the stored layout (other keys are kept).
pub fn save_layout(values: &[(&str, String)]) {
    let mut map = load_layout();
    for (k, v) in values {
        map.insert((*k).to_string(), v.clone());
    }
    let mut lines: Vec<String> = map.iter().map(|(k, v)| format!("{k}={v}")).collect();
    lines.sort();
    write_lines("layout.txt", &lines);
}
