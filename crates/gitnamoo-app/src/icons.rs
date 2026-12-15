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

const ALL: &[(&str, &[u8])] = &[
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
