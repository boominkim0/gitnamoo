//! File lists shown flat or as a folder tree, with the choice saved app-wide.

use std::collections::{BTreeMap, HashSet};

use gpui::{App, Global, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div, prelude::*, px, svg};

use crate::{icons, recent, theme};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileView {
    List,
    Tree,
}

struct FileViewSetting(FileView);
impl Global for FileViewSetting {}

pub fn init(cx: &mut App) {
    let tree = recent::load_layout().get("file_view").map(String::as_str) == Some("tree");
    cx.set_global(FileViewSetting(if tree { FileView::Tree } else { FileView::List }));
}

pub fn current(cx: &App) -> FileView {
    cx.try_global::<FileViewSetting>().map_or(FileView::List, |s| s.0)
}

pub fn set(view: FileView, cx: &mut App) {
    cx.set_global(FileViewSetting(view));
    recent::save_layout(&[("file_view", if view == FileView::Tree { "tree" } else { "list" }.to_string())]);
    cx.refresh_windows();
}

/// Segmented list/tree switch.
pub fn toggle(id: &'static str, cx: &App) -> impl IntoElement {
    let cur = current(cx);
    let button = |key: &'static str, icon: &'static str, view: FileView| {
        let active = cur == view;
        div()
            .id(key)
            .w(px(22.))
            .h(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .when(active, |d| d.bg(theme::bg()).border_1().border_color(theme::border()))
            .when(!active, |d| d.hover(|s| s.bg(theme::hover())))
            .child(svg().path(icon).size(px(13.)).text_color(if active { theme::accent() } else { theme::text_muted() }))
            .on_click(move |_, _, cx| set(view, cx))
    };
    div()
        .id(id)
        .flex()
        .gap_px()
        .p_px()
        .rounded_md()
        .bg(theme::toolbar_bg())
        .child(button("fv-list", icons::LIST, FileView::List))
        .child(button("fv-tree", icons::TREE, FileView::Tree))
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    /// `path` is the full directory path (used for collapse state and staging).
    Dir { path: String, name: String, collapsed: bool },
    /// `ix` indexes the caller's file list; `name` is what to display.
    File { ix: usize, name: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub depth: u16,
    pub kind: RowKind,
}

#[derive(Default)]
struct Node {
    dirs: BTreeMap<String, Node>,
    files: Vec<(String, usize)>,
}

/// Rows to display for `paths` (`(caller index, path)`).
pub fn rows(paths: &[(usize, &str)], view: FileView, collapsed: &HashSet<String>) -> Vec<Row> {
    if view == FileView::List {
        return paths
            .iter()
            .map(|(ix, p)| Row { depth: 0, kind: RowKind::File { ix: *ix, name: (*p).to_string() } })
            .collect();
    }
    let mut root = Node::default();
    for (ix, p) in paths {
        let mut node = &mut root;
        let mut parts: Vec<&str> = p.split('/').collect();
        let file = parts.pop().unwrap_or("");
        for d in parts {
            node = node.dirs.entry(d.to_string()).or_default();
        }
        node.files.push((file.to_string(), *ix));
    }
    let mut out = Vec::new();
    emit(&root, "", 0, collapsed, &mut out);
    out
}

fn emit(node: &Node, prefix: &str, depth: u16, collapsed: &HashSet<String>, out: &mut Vec<Row>) {
    for (name, child) in &node.dirs {
        // Fold chains of single folders into one row: `src/app/ui`.
        let mut name = name.clone();
        let mut child = child;
        while child.files.is_empty() && child.dirs.len() == 1 {
            let (n, c) = child.dirs.iter().next().unwrap();
            name = format!("{name}/{n}");
            child = c;
        }
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let is_collapsed = collapsed.contains(&path);
        out.push(Row { depth, kind: RowKind::Dir { path: path.clone(), name, collapsed: is_collapsed } });
        if !is_collapsed {
            emit(child, &path, depth + 1, collapsed, out);
        }
    }
    let mut files = node.files.clone();
    files.sort();
    for (name, ix) in files {
        out.push(Row { depth, kind: RowKind::File { ix, name } });
    }
}

/// Indices of files in display order (for shift-click ranges).
pub fn file_order(rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .filter_map(|r| match r.kind {
            RowKind::File { ix, .. } => Some(ix),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_rows() {
        let paths = [(0, "src/app/main.rs"), (1, "src/app/ui.rs"), (2, "README.md"), (3, "src/lib.rs"), (4, "a/b/c/d.txt")];
        let r = rows(&paths, FileView::Tree, &HashSet::new());
        let shown: Vec<String> = r
            .iter()
            .map(|r| match &r.kind {
                RowKind::Dir { name, .. } => format!("{}{name}/", "  ".repeat(r.depth as usize)),
                RowKind::File { name, .. } => format!("{}{name}", "  ".repeat(r.depth as usize)),
            })
            .collect();
        assert_eq!(shown, ["a/b/c/", "  d.txt", "src/", "  app/", "    main.rs", "    ui.rs", "  lib.rs", "README.md"]);
        assert_eq!(file_order(&r), [4, 0, 1, 3, 2]);

        let collapsed: HashSet<String> = ["src/app".to_string()].into_iter().collect();
        let r = rows(&paths, FileView::Tree, &collapsed);
        assert!(r.iter().all(|r| !matches!(&r.kind, RowKind::File { name, .. } if name == "main.rs")));
        assert_eq!(rows(&paths, FileView::List, &HashSet::new()).len(), 5);
    }
}
