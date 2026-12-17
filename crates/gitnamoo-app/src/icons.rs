//! Icons compiled into the binary and served to gpui's `svg()` element.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub const BRANCH: &str = "icons/branch.svg";
pub const FETCH: &str = "icons/fetch.svg";
pub const PULL: &str = "icons/pull.svg";
pub const PUSH: &str = "icons/push.svg";
pub const STASH: &str = "icons/stash.svg";
pub const CHANGES: &str = "icons/changes.svg";
pub const COMMITS: &str = "icons/commits.svg";
pub const SIDEBAR: &str = "icons/sidebar.svg";
pub const LIST: &str = "icons/list.svg";
pub const TREE: &str = "icons/tree.svg";
pub const FOLDER: &str = "icons/folder.svg";
pub const CLOUD: &str = "icons/cloud.svg";
pub const CURRENT: &str = "icons/current.svg";
pub const TERMINAL: &str = "icons/terminal.svg";
pub const SETTINGS: &str = "icons/settings.svg";
pub const OPEN_TAB: &str = "icons/open-tab.svg";
pub const CHEVRON_DOWN: &str = "icons/chevron-down.svg";
pub const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
pub const SEARCH: &str = "icons/search.svg";
pub const CLOSE: &str = "icons/close.svg";
pub const TAG: &str = "icons/tag.svg";
pub const BELL: &str = "icons/bell.svg";
pub const HISTORY: &str = "icons/history.svg";
pub const BLAME: &str = "icons/blame.svg";
pub const INFO: &str = "icons/info.svg";
pub const EXPAND: &str = "icons/expand.svg";
pub const COLLAPSE: &str = "icons/collapse.svg";
pub const MODE_DIFF: &str = "icons/mode-diff.svg";
pub const MODE_SPLIT: &str = "icons/mode-split.svg";
pub const MODE_BEFORE: &str = "icons/mode-before.svg";
pub const MODE_AFTER: &str = "icons/mode-after.svg";
pub const MODE_CURRENT: &str = "icons/mode-current.svg";

const ALL: &[(&str, &[u8])] = &[
    (SETTINGS, include_bytes!("../assets/icons/settings.svg")),
    (OPEN_TAB, include_bytes!("../assets/icons/open-tab.svg")),
    (CHEVRON_DOWN, include_bytes!("../assets/icons/chevron-down.svg")),
    (CHEVRON_RIGHT, include_bytes!("../assets/icons/chevron-right.svg")),
    (BRANCH, include_bytes!("../assets/icons/branch.svg")),
    (FETCH, include_bytes!("../assets/icons/fetch.svg")),
    (PULL, include_bytes!("../assets/icons/pull.svg")),
    (PUSH, include_bytes!("../assets/icons/push.svg")),
    (STASH, include_bytes!("../assets/icons/stash.svg")),
    (CHANGES, include_bytes!("../assets/icons/changes.svg")),
    (COMMITS, include_bytes!("../assets/icons/commits.svg")),
    (SIDEBAR, include_bytes!("../assets/icons/sidebar.svg")),
    (LIST, include_bytes!("../assets/icons/list.svg")),
    (TREE, include_bytes!("../assets/icons/tree.svg")),
    (FOLDER, include_bytes!("../assets/icons/folder.svg")),
    (CLOUD, include_bytes!("../assets/icons/cloud.svg")),
    (CURRENT, include_bytes!("../assets/icons/current.svg")),
    (TERMINAL, include_bytes!("../assets/icons/terminal.svg")),
    (SEARCH, include_bytes!("../assets/icons/search.svg")),
    (CLOSE, include_bytes!("../assets/icons/close.svg")),
    (TAG, include_bytes!("../assets/icons/tag.svg")),
    (BELL, include_bytes!("../assets/icons/bell.svg")),
    (HISTORY, include_bytes!("../assets/icons/history.svg")),
    (BLAME, include_bytes!("../assets/icons/blame.svg")),
    (INFO, include_bytes!("../assets/icons/info.svg")),
    (EXPAND, include_bytes!("../assets/icons/expand.svg")),
    (COLLAPSE, include_bytes!("../assets/icons/collapse.svg")),
    (MODE_DIFF, include_bytes!("../assets/icons/mode-diff.svg")),
    (MODE_SPLIT, include_bytes!("../assets/icons/mode-split.svg")),
    (MODE_BEFORE, include_bytes!("../assets/icons/mode-before.svg")),
    (MODE_AFTER, include_bytes!("../assets/icons/mode-after.svg")),
    (MODE_CURRENT, include_bytes!("../assets/icons/mode-current.svg")),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(ALL.iter().find(|(p, _)| *p == path).map(|(_, b)| Cow::Borrowed(*b)))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ALL.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| (*p).into()).collect())
    }
}

/// The app logo (the app icon without its shadow and margin) for use in the UI.
pub fn logo() -> std::sync::Arc<gpui::Image> {
    static LOGO: std::sync::OnceLock<std::sync::Arc<gpui::Image>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| {
        std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, include_bytes!("../assets/appicon/logo.png").to_vec()))
    })
    .clone()
}

/// The logo at `size` points, with the app icon's corner rounding.
pub fn logo_img(size: f32) -> gpui::Img {
    use gpui::Styled;
    gpui::img(logo()).size(gpui::px(size)).flex_shrink_0().rounded(gpui::px(size * 0.22))
}

#[cfg(test)]
mod tests {
    /// Every svg in assets/icons is embedded, so a new icon can't render blank.
    #[test]
    fn every_icon_file_is_embedded() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            if name.ends_with(".svg") {
                let path = format!("icons/{name}");
                assert!(super::ALL.iter().any(|(p, _)| *p == path), "{path} is not listed in icons::ALL");
            }
        }
    }
}
