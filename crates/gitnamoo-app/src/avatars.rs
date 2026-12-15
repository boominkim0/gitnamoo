//! Author photos from Gravatar (like Fork / SourceTree), cached on disk.
//!
//! Only the SHA-256 of the trimmed, lower-cased e-mail is sent to gravatar.com.
//! Images are stored in `~/Library/Caches/gitnamoo/avatars/<hash>.png`; a
//! `<hash>.none` marker records "no photo" so it is not asked again for 7 days.
//! The feature can be switched off from the menu, which stops all requests.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use gpui::{App, Global};
use sha2::{Digest, Sha256};

use crate::recent;

const RETRY_MISSING_AFTER: Duration = Duration::from_secs(7 * 24 * 3600);
/// At most this many downloads at once.
const MAX_IN_FLIGHT: usize = 4;

#[derive(Clone)]
enum State {
    Pending,
    Ready(Arc<std::path::Path>),
    Missing,
}

#[derive(Default)]
struct Inner {
    by_email: HashMap<String, State>,
    in_flight: usize,
}

pub struct Avatars {
    enabled: bool,
    inner: Arc<Mutex<Inner>>,
}

impl Global for Avatars {}

pub fn init(cx: &mut App) {
    let enabled = recent::load_layout().get("gravatar").map(String::as_str) != Some("off");
    cx.set_global(Avatars { enabled, inner: Arc::default() });
}

pub fn enabled(cx: &App) -> bool {
    cx.try_global::<Avatars>().is_some_and(|a| a.enabled)
}

pub fn toggle(cx: &mut App) {
    let on = !enabled(cx);
    if let Some(a) = cx.try_global::<Avatars>() {
        let inner = a.inner.clone();
        cx.set_global(Avatars { enabled: on, inner });
    }
    recent::save_layout(&[("gravatar", if on { "on" } else { "off" }.to_string())]);
    cx.refresh_windows();
}

fn cache_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Caches/gitnamoo/avatars"))
}

fn hash(email: &str) -> String {
    let digest = Sha256::digest(email.trim().to_lowercase().as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Photo for `email` if one is available; otherwise starts a download (once)
/// and returns `None` so the caller draws the letter avatar meanwhile.
pub fn photo(email: &str, cx: &App) -> Option<Arc<std::path::Path>> {
    let avatars = cx.try_global::<Avatars>()?;
    if !avatars.enabled || email.trim().is_empty() {
        return None;
    }
    let key = email.trim().to_lowercase();
    let mut inner = avatars.inner.lock().ok()?;
    match inner.by_email.get(&key) {
        Some(State::Ready(p)) => return Some(p.clone()),
        Some(State::Pending | State::Missing) => return None,
        None => {}
    }

    let dir = cache_dir()?;
    let h = hash(&key);
    let png = dir.join(format!("{h}.png"));
    if png.exists() {
        let p: Arc<std::path::Path> = png.into();
        inner.by_email.insert(key, State::Ready(p.clone()));
        return Some(p);
    }
    let none = dir.join(format!("{h}.none"));
    let recently_missing = std::fs::metadata(&none)
        .and_then(|m| m.modified())
        .is_ok_and(|t| SystemTime::now().duration_since(t).unwrap_or_default() < RETRY_MISSING_AFTER);
    if recently_missing {
        inner.by_email.insert(key, State::Missing);
        return None;
    }
    if inner.in_flight >= MAX_IN_FLIGHT {
        return None; // asked again on a later frame
    }
    inner.in_flight += 1;
    inner.by_email.insert(key.clone(), State::Pending);
    drop(inner);

    let shared = avatars.inner.clone();
    let task = cx.background_executor().spawn(async move { download(&h, &dir) });
    cx.spawn(async move |cx| {
        let result = task.await;
        if let Ok(mut inner) = shared.lock() {
            inner.in_flight -= 1;
            inner.by_email.insert(key, match result {
                Some(p) => State::Ready(p.into()),
                None => State::Missing,
            });
        }
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
    None
}

/// Fetch `https://gravatar.com/avatar/<hash>`; `d=404` makes "no photo" a 404.
fn download(hash: &str, dir: &std::path::Path) -> Option<PathBuf> {
    std::fs::create_dir_all(dir).ok()?;
    let url = format!("https://www.gravatar.com/avatar/{hash}?s=64&d=404");
    let png = dir.join(format!("{hash}.png"));
    match ureq::get(&url).call() {
        Ok(mut resp) => {
            let bytes = resp.body_mut().with_config().limit(512 * 1024).read_to_vec().ok()?;
            std::fs::write(&png, bytes).ok()?;
            Some(png)
        }
        Err(ureq::Error::StatusCode(404)) => {
            let _ = std::fs::write(dir.join(format!("{hash}.none")), b"");
            None
        }
        // Network errors: not cached, retried next launch.
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hash_is_normalised() {
        // Gravatar spec: SHA-256 of the trimmed, lower-cased address.
        assert_eq!(super::hash(" Foo@Example.COM "), super::hash("foo@example.com"));
        assert_eq!(super::hash("foo@example.com").len(), 64);
    }
}
