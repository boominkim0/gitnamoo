//! "New tab" screen: pick a repository from the recent list or the work
//! folders on the left; the right side shows what the selected repository is.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gitnamoo_core::{cli, date};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Subscription, FontWeight, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled,
    Window, div, prelude::*, px,
};

use crate::input::{EnterPressed, TextInput};
use crate::selection::{Doc, SelectHost, Selection};
use crate::CopyText;
use crate::{recent, scrollbar, theme};

#[path = "bulk_register.rs"]
mod bulk_register;
use bulk_register::{BulkEvent, BulkPanel};

/// Emitted when the user opens a repository.
pub struct Picked(pub PathBuf);

/// Emitted when the user opens several repositories at once.
pub struct PickedMany(pub Vec<PathBuf>);

const RECENT_SHOWN: usize = 10;
const README_MAX_BYTES: u64 = 128 * 1024;
const README_MAX_LINES: usize = 400;

/// Everything shown on the right for one repository (loaded in the background).
#[derive(Clone, Default)]
struct RepoInfo {
    overview: cli::Overview,
    /// e.g. ("Node.js", ["이름: app", "버전: 1.2.0"])
    projects: Vec<(String, Vec<String>)>,
    readme: Option<(String, String)>,
    top_level: Vec<(String, bool)>,
}

pub struct Picker {
    pub focus: FocusHandle,
    recent: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    /// Repositories found in each work folder (same order as `folders`).
    found: Vec<Vec<PathBuf>>,
    scanning: bool,
    selected: Option<PathBuf>,
    info: Option<(PathBuf, RepoInfo)>,
    search: Entity<TextInput>,
    sidebar_scroll: gpui::ScrollHandle,
    info_scroll: gpui::ScrollHandle,
    /// Collapsed sidebar sections: "recent", "folders", or a work-folder path.
    collapsed: HashSet<String>,
    /// Repositories added with "저장소 등록" (bulk_register.rs).
    registered: Vec<PathBuf>,
    /// The "저장소 등록" panel, shown on the right while open.
    bulk: Option<(Entity<BulkPanel>, Subscription)>,
    /// Mouse selection over the text on the right (every text block is selectable).
    selection: Selection,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Picked> for Picker {}
impl EventEmitter<PickedMany> for Picker {}

impl Picker {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let recent: Vec<PathBuf> = recent::list().into_iter().take(RECENT_SHOWN).collect();
        let search = cx.new(|cx| TextInput::new("저장소 검색", cx));
        let subs = vec![
            // Re-filter as the query changes.
            cx.observe(&search, |_, _, cx| cx.notify()),
            // Enter opens the first match.
            cx.subscribe(&search, |this, _, _: &EnterPressed, cx| {
                if let Some(p) = this.matches(cx).into_iter().next() {
                    cx.emit(Picked(p));
                }
            }),
        ];
        let collapsed = recent::load_layout()
            .get("picker_collapsed")
            .map(|v| v.split('|').filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        let mut this = Self {
            sidebar_scroll: gpui::ScrollHandle::new(),
            info_scroll: gpui::ScrollHandle::new(),
            search,
            collapsed,
            _subs: subs,
            focus: cx.focus_handle(),
            selected: recent.first().cloned(),
            recent,
            folders: recent::work_folders(),
            found: Vec::new(),
            scanning: false,
            info: None,
            registered: bulk_register::openable_paths(),
            bulk: None,
            selection: Selection::new(gpui::UniformListScrollHandle::new(), 20.),
        };
        this.rescan(cx);
        if let Some(p) = this.selected.clone() {
            this.select(p, cx);
        }
        this
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut App) {
        let search = self.search.clone();
        search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text().trim().to_lowercase()
    }

    /// Repositories whose name or path contains the query (recent first, no duplicates).
    fn matches(&self, cx: &App) -> Vec<PathBuf> {
        let q = self.query(cx);
        let mut seen = HashSet::new();
        self.recent
            .iter()
            .chain(self.found.iter().flatten())
            .chain(self.registered.iter())
            .filter(|p| seen.insert((*p).clone()))
            .filter(|p| q.is_empty() || p.display().to_string().to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    fn toggle(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        let v: Vec<&str> = self.collapsed.iter().map(String::as_str).collect();
        recent::save_layout(&[("picker_collapsed", v.join("|"))]);
        cx.notify();
    }

    /// Re-read the work folders in the background.
    fn rescan(&mut self, cx: &mut Context<Self>) {
        let folders = self.folders.clone();
        self.scanning = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { folders.iter().map(|f| recent::scan(f)).collect::<Vec<_>>() })
                .await;
            this.update(cx, |this, cx| {
                this.found = found;
                this.scanning = false;
                if this.selected.is_none() {
                    if let Some(p) = this.found.iter().flatten().next().cloned() {
                        this.select(p, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_folders(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        recent::set_work_folders(&folders);
        self.folders = folders;
        self.rescan(cx);
    }

    fn add_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("작업 폴더로 추가".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |this, cx| {
                    let mut folders = this.folders.clone();
                    for p in paths {
                        if !folders.contains(&p) {
                            folders.push(p);
                        }
                    }
                    this.set_folders(folders, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn remove_folder(&mut self, ix: usize, cx: &mut Context<Self>) {
        let mut folders = self.folders.clone();
        if ix < folders.len() {
            folders.remove(ix);
            self.set_folders(folders, cx);
        }
    }

    pub fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("열기".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(p) = paths.pop()
            {
                this.update(cx, |_, cx| cx.emit(Picked(p))).ok();
            }
        })
        .detach();
    }

    /// "저장소 등록…" opens the panel on the right, or closes it when it is open
    /// (picking a repository on the left closes it too).
    fn open_bulk(&mut self, cx: &mut Context<Self>) {
        if self.bulk.take().is_some() {
            cx.notify();
            return;
        }
        let panel = cx.new(BulkPanel::new);
        let sub = cx.subscribe(&panel, |this, _, ev: &BulkEvent, cx| match ev {
            BulkEvent::Open(paths) => cx.emit(PickedMany(paths.clone())),
            BulkEvent::FoldersChanged => {
                this.folders = recent::work_folders();
                this.rescan(cx);
            }
            BulkEvent::Registered => {
                this.registered = bulk_register::openable_paths();
                cx.notify();
            }
        });
        self.bulk = Some((panel, sub));
        cx.notify();
    }

    fn select(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.selected = Some(path.clone());
        cx.notify();
        if self.info.as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let info = cx.background_executor().spawn(async move { load_info(&p) }).await;
            this.update(cx, |this, cx| {
                if this.selected.as_ref() == Some(&path) {
                    this.info = Some((path, info));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn repo_row(&self, id: SharedString, path: &Path, cx: &mut Context<Self>) -> impl IntoElement {
        let p = path.to_path_buf();
        let selected = self.selected.as_deref() == Some(path);
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .mx_2()
            .px_2()
            .py(px(5.))
            .rounded_md()
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::selection()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::hover())))
            .child(initial_badge(path, 22.))
            .child(div().min_w_0().truncate().text_sm().child(name(path)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.click_count() >= 2 {
                    cx.emit(Picked(p.clone()));
                } else {
                    this.bulk = None;
                    this.select(p.clone(), cx);
                }
            }))
    }

    /// Logo, search and "저장소 등록": pinned above the scrolling list.
    fn render_sidebar_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px_3()
                    .pt(px(14.))
                    .child(crate::icons::logo_img(22.).border_1().border_color(theme::border()))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child("gitnamoo")),
            )
            .child(
                div().p_3().flex().flex_col().gap_2().child(self.search.clone()).child(
                    div()
                        .id("bulk-open-panel")
                        .px_3()
                        .py(px(5.))
                        .rounded_md()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::on_accent())
                        .bg(theme::accent())
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .flex()
                        .justify_center()
                        .child("저장소 등록…")
                        .on_click(cx.listener(|this, _, _, cx| this.open_bulk(cx))),
                ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("picker-sidebar")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .pt_1()
            .pb_4();

        // Searching: one flat list of matches.
        if !self.query(cx).is_empty() {
            let matches = self.matches(cx);
            list = list.child(section_label(format!("검색 결과 ({})", matches.len())));
            if matches.is_empty() {
                list = list.child(div().px_4().text_sm().text_color(theme::text_muted()).child("일치하는 저장소가 없습니다"));
            }
            for (i, p) in matches.iter().enumerate() {
                list = list.child(self.repo_row(SharedString::from(format!("match-{i}")), p, cx));
            }
            return list;
        }

        let recent_open = !self.collapsed.contains("recent");
        list = list.child(toggle_header("recent", format!("최근 ({})", self.recent.len()), recent_open, None, cx));
        if recent_open {
            if self.recent.is_empty() {
                list = list.child(div().px_4().text_sm().text_color(theme::text_muted()).child("없음"));
            }
            for (i, p) in self.recent.clone().iter().enumerate() {
                list = list.child(self.repo_row(SharedString::from(format!("recent-{i}")), p, cx));
            }
        }

        if !self.registered.is_empty() {
            let open = !self.collapsed.contains("registered");
            list = list.child(toggle_header("registered", format!("등록한 저장소 ({})", self.registered.len()), open, None, cx));
            if open {
                for (i, p) in self.registered.clone().iter().enumerate() {
                    list = list.child(self.repo_row(SharedString::from(format!("registered-{i}")), p, cx));
                }
            }
        }

        let folders_open = !self.collapsed.contains("folders");
        let buttons = div()
            .flex()
            .gap_1()
            .child(tiny_button("rescan", "다시 검색", cx.listener(|this, _, _, cx| this.rescan(cx))))
            .child(tiny_button("add-folder", "+ 폴더", cx.listener(|this, _, _, cx| this.add_folder(cx))))
            .into_any_element();
        let title = if self.scanning { "작업 폴더 (검색 중…)".to_string() } else { "작업 폴더".to_string() };
        list = list.child(toggle_header("folders", title, folders_open, Some(buttons), cx));
        if !folders_open {
            return list;
        }
        if self.folders.is_empty() {
            list = list.child(
                div().px_4().text_sm().text_color(theme::text_muted()).child("'+ 폴더'로 저장소를 모아둔 폴더를 추가하세요"),
            );
        }
        for (fi, folder) in self.folders.clone().iter().enumerate() {
            let key = folder.display().to_string();
            let open = !self.collapsed.contains(&key);
            let repos = self.found.get(fi).cloned().unwrap_or_default();
            let group = SharedString::from(format!("wf-{fi}"));
            let k = key.clone();
            list = list.child(
                div()
                    .id(("folder", fi))
                    .group(group.clone())
                    .flex()
                    .items_center()
                    .gap_1()
                    .mt_1()
                    .pl_3()
                    .pr_3()
                    .py_1()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::text()))
                    .child(div().w(px(12.)).flex().justify_center().child(if open { "▾" } else { "▸" }))
                    .child(div().flex_1().min_w_0().truncate().child(format!("{} ({})", tilde(folder), repos.len())))
                    .child(
                        div()
                            .id(("remove-folder", fi))
                            .px_1()
                            .rounded_sm()
                            .invisible()
                            .group_hover(group, |s| s.visible())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::border()))
                            .child("목록에서 빼기")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.remove_folder(fi, cx)
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(k.clone(), cx))),
            );
            if !open {
                continue;
            }
            if repos.is_empty() && !self.scanning {
                list = list.child(div().px_4().text_xs().text_color(theme::text_dim()).child("저장소 없음"));
            }
            for (ri, p) in repos.iter().enumerate() {
                list = list.child(self.repo_row(SharedString::from(format!("found-{fi}-{ri}")), p, cx));
            }
        }
        list
    }

    /// Selectable text: the next selection document after `n`.
    fn sel(&self, n: &mut u32, text: impl Into<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        *n += 1;
        self.selection.text(Doc::Info(*n), 0, text, cx)
    }

    fn copy_text(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.selection.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
        }
    }

    fn render_info(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(path) = self.selected.clone() else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(crate::icons::logo_img(88.).border_1().border_color(theme::border()).mb(px(8.)))
                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::text()).child("gitnamoo"))
                .child(div().text_sm().text_color(theme::text_muted()).child(if cfg!(target_os = "macos") { "왼쪽에서 저장소를 고르거나, ⌘O로 다른 폴더를 여세요" } else { "왼쪽에서 저장소를 고르거나, Ctrl+O로 다른 폴더를 여세요" }))
                .into_any_element();
        };
        let info = self.info.as_ref().filter(|(p, _)| *p == path).map(|(_, i)| i.clone());
        let open_path = path.clone();
        // Each text block is its own selection document, numbered in render order.
        let mut n = 0u32;
        let header = div()
            .flex()
            .items_start()
            .gap_4()
            .child(initial_badge(&path, 48.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).truncate().child(self.sel(&mut n, name(&path), cx)))
                    .child(div().text_sm().font_family(theme::MONO).text_color(theme::text_muted()).child(self.sel(&mut n, tilde(&path), cx))),
            )
            .child(
                div()
                    .id("open-repo")
                    .px_5()
                    .py_2()
                    .rounded_md()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::on_accent())
                    .bg(theme::accent())
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .child("열기")
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Picked(open_path.clone())))),
            );

        let mut body = div()
            .id("picker-info")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.info_scroll)
            .p_6()
            .flex()
            .flex_col()
            .gap_5()
            .child(header);

        let Some(info) = info else {
            return body.child(div().text_sm().text_color(theme::text_muted()).child("불러오는 중…")).into_any_element();
        };

        // Git facts.
        let o = &info.overview;
        let mut facts = div().flex().flex_col().gap_1().text_sm();
        let mut fact = |k: &str, v: String| {
            div()
                .flex()
                .gap_3()
                .child(div().w(px(72.)).flex_shrink_0().text_color(theme::text_muted()).child(self.sel(&mut n, k, cx)))
                .child(div().min_w_0().child(self.sel(&mut n, v, cx)))
        };
        facts = facts.child(fact("브랜치", o.branch.clone().unwrap_or_else(|| "(detached HEAD)".into())));
        if let Some((s, a, t)) = &o.last_commit {
            facts = facts.child(fact("최근 커밋", format!("{s} — {a}, {}", date::format_list(*t, date::now()))));
        }
        facts = facts.child(fact("변경 사항", if o.changes == 0 { "없음".into() } else { format!("{}개 파일", o.changes) }));
        for (n, url) in &o.remotes {
            facts = facts.child(fact("원격", format!("{n}  {url}")));
        }
        body = body.child(card("저장소", facts.into_any_element()));

        if !info.projects.is_empty() {
            let mut p = div().flex().flex_col().gap_2().text_sm();
            for (kind, lines) in &info.projects {
                p = p.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_px()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(self.sel(&mut n, kind.clone(), cx)))
                        .children(lines.iter().map(|l| div().text_color(theme::text_muted()).child(self.sel(&mut n, l.clone(), cx)))),
                );
            }
            body = body.child(card("프로젝트", p.into_any_element()));
        }

        if !info.top_level.is_empty() {
            let mut grid = div().flex().flex_wrap().gap_2().text_xs();
            for (name, is_dir) in &info.top_level {
                grid = grid.child(
                    div()
                        .px_2()
                        .py(px(2.))
                        .rounded_sm()
                        .bg(theme::sidebar_bg())
                        .border_1()
                        .border_color(theme::border())
                        .font_family(theme::MONO)
                        .child(self.sel(&mut n, if *is_dir { format!("{name}/") } else { name.clone() }, cx)),
                );
            }
            body = body.child(card("최상위 항목", grid.into_any_element()));
        }

        match &info.readme {
            Some((file, text)) => {
                let readme = render_markdown(text, &mut |t| self.sel(&mut n, t, cx));
                body = body.child(card(file, readme.into_any_element()))
            }
            None => body = body.child(div().text_sm().text_color(theme::text_muted()).child("README 파일이 없습니다")),
        }
        body.into_any_element()
    }
}

// ------------------------------------------------------------------ loading

fn load_info(path: &Path) -> RepoInfo {
    let overview = cli::overview(path);
    let readme = ["README.md", "readme.md", "Readme.md", "README.markdown", "README.rst", "README.txt", "README"]
        .iter()
        .map(|n| path.join(n))
        .find(|p| p.is_file())
        .and_then(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            let bytes = std::fs::read(&p).ok()?;
            let bytes = &bytes[..bytes.len().min(README_MAX_BYTES as usize)];
            let mut text = String::from_utf8_lossy(bytes).into_owned();
            if meta.len() > README_MAX_BYTES {
                text.push_str("\n\n…(이하 생략)");
            }
            Some((p.file_name()?.to_string_lossy().into_owned(), text))
        });
    let mut top_level: Vec<(String, bool)> = std::fs::read_dir(path)
        .map(|it| {
            it.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    (!n.starts_with('.') && n != "node_modules" && n != "target").then(|| (n, e.path().is_dir()))
                })
                .collect()
        })
        .unwrap_or_default();
    top_level.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    top_level.truncate(40);
    RepoInfo { overview, projects: detect_projects(path), readme, top_level }
}

/// Recognise common project manifests and pull out their key fields.
fn detect_projects(path: &Path) -> Vec<(String, Vec<String>)> {
    let read = |f: &str| std::fs::read_to_string(path.join(f)).ok();
    let mut out = Vec::new();
    if let Some(t) = read("package.json") {
        let mut lines = Vec::new();
        for key in ["name", "version", "description"] {
            if let Some(v) = json_string(&t, key) {
                lines.push(format!("{key}: {v}"));
            }
        }
        let scripts = json_object_keys(&t, "scripts");
        if !scripts.is_empty() {
            lines.push(format!("scripts: {}", scripts.join(", ")));
        }
        out.push(("Node.js (package.json)".to_string(), lines));
    }
    if let Some(t) = read("Cargo.toml") {
        let lines = ["name", "version", "description"]
            .iter()
            .filter_map(|k| toml_value(&t, k).map(|v| format!("{k}: {v}")))
            .collect();
        out.push(("Rust (Cargo.toml)".to_string(), lines));
    }
    if let Some(t) = read("pubspec.yaml") {
        let lines = ["name", "version", "description"]
            .iter()
            .filter_map(|k| yaml_value(&t, k).map(|v| format!("{k}: {v}")))
            .collect();
        out.push(("Flutter/Dart (pubspec.yaml)".to_string(), lines));
    }
    if let Some(t) = read("go.mod") {
        let module = t.lines().find_map(|l| l.strip_prefix("module ")).map(|m| format!("module: {}", m.trim()));
        out.push(("Go (go.mod)".to_string(), module.into_iter().collect()));
    }
    if let Some(t) = read("pyproject.toml") {
        let lines = ["name", "version"].iter().filter_map(|k| toml_value(&t, k).map(|v| format!("{k}: {v}"))).collect();
        out.push(("Python (pyproject.toml)".to_string(), lines));
    }
    for (file, kind) in [
        ("build.gradle", "Android/Gradle"),
        ("build.gradle.kts", "Android/Gradle"),
        ("Podfile", "iOS (CocoaPods)"),
        ("Package.swift", "Swift Package"),
        ("Dockerfile", "Docker"),
        ("docker-compose.yml", "Docker Compose"),
        ("Makefile", "Makefile"),
    ] {
        if path.join(file).exists() && !out.iter().any(|(k, _)| k.starts_with(kind)) {
            out.push((format!("{kind} ({file})"), Vec::new()));
        }
    }
    out
}

/// `"key": "value"` at any depth (first match) — enough for package.json headers.
fn json_string(text: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let rest = &text[text.find(&pat)? + pat.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// Keys of `"key": { ... }` (one level, no nesting inside).
fn json_object_keys(text: &str, key: &str) -> Vec<String> {
    let pat = format!("\"{key}\"");
    let Some(start) = text.find(&pat) else { return Vec::new() };
    let rest = &text[start + pat.len()..];
    let Some(open) = rest.find('{') else { return Vec::new() };
    let Some(close) = rest[open..].find('}') else { return Vec::new() };
    rest[open + 1..open + close]
        .split(',')
        .filter_map(|e| e.split(':').next())
        .map(|k| k.trim().trim_matches('"').to_string())
        .filter(|k| !k.is_empty())
        .collect()
}

fn toml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
    })
}

fn yaml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l.strip_prefix(key)?.strip_prefix(':')?;
        Some(v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
    })
}

// ---------------------------------------------------------------- rendering

/// Minimal Markdown: headings, lists, code blocks, quotes, paragraphs.
/// Inline markup is simplified to plain text.
fn render_markdown(text: &str, sel: &mut dyn FnMut(String) -> AnyElement) -> gpui::Div {
    let mut out = div().flex().flex_col().gap_1().text_sm();
    let mut code: Option<Vec<String>> = None;
    for (n, raw) in text.lines().enumerate() {
        if n >= README_MAX_LINES {
            out = out.child(div().text_xs().text_color(theme::text_muted()).child("…(README가 길어 일부만 표시합니다)"));
            break;
        }
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            match code.take() {
                Some(lines) => out = out.child(code_block(lines, sel)),
                None => code = Some(Vec::new()),
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(line.replace('\t', "    "));
            continue;
        }
        let t = line.trim_start();
        if t.is_empty() {
            out = out.child(div().h(px(6.)));
        } else if let Some(h) = t.strip_prefix("# ") {
            out = out.child(div().pt_2().text_xl().font_weight(FontWeight::BOLD).child(sel(inline(h))));
        } else if let Some(h) = t.strip_prefix("## ") {
            out = out.child(div().pt_2().text_lg().font_weight(FontWeight::BOLD).child(sel(inline(h))));
        } else if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("#### ")) {
            out = out.child(div().pt_1().font_weight(FontWeight::SEMIBOLD).child(sel(inline(h))));
        } else if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) {
            let indent = (line.len() - t.len()) as f32 * 6.0;
            out = out.child(
                div()
                    .flex()
                    .gap_2()
                    .pl(px(8. + indent))
                    .child(div().text_color(theme::text_muted()).child("•"))
                    .child(div().min_w_0().whitespace_normal().child(sel(inline(item)))),
            );
        } else if let Some(q) = t.strip_prefix("> ") {
            out = out.child(
                div().pl_3().border_l_2().border_color(theme::border()).text_color(theme::text_muted()).child(sel(inline(q))),
            );
        } else if t.starts_with("<") || t.starts_with("![") || t.chars().all(|c| matches!(c, '-' | '=' | '*' | '_' | '|' | ':' | ' ')) {
            // HTML, images and rules/table separators are skipped.
        } else {
            out = out.child(div().whitespace_normal().child(sel(inline(t))));
        }
    }
    if let Some(lines) = code {
        out = out.child(code_block(lines, sel));
    }
    out
}

fn code_block(lines: Vec<String>, sel: &mut dyn FnMut(String) -> AnyElement) -> gpui::Div {
    div()
        .my_1()
        .p_3()
        .rounded_md()
        .bg(theme::sidebar_bg())
        .border_1()
        .border_color(theme::border())
        .font_family(theme::MONO)
        .text_xs()
        .children(lines.into_iter().map(|l| div().whitespace_nowrap().child(sel(if l.is_empty() { " ".to_string() } else { l }))))
}

/// Strip inline Markdown: `**b**`, `*i*`, `` `c` ``, `[text](url)` → plain text.
fn inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match (after.find("]("), after.find(')')) {
            (Some(close), Some(end)) if close < end => {
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

fn section_label(title: String) -> impl IntoElement {
    div().px_4().pt_2().pb_1().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::text_muted()).child(title)
}

/// Collapsible section header with optional buttons on the right.
fn toggle_header(
    key: &'static str,
    title: String,
    open: bool,
    buttons: Option<gpui::AnyElement>,
    cx: &mut Context<Picker>,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("section-{key}")))
        .flex()
        .items_center()
        .gap_1()
        .pl_2()
        .pr_3()
        .pt_3()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .cursor_pointer()
        .hover(|s| s.text_color(theme::text()))
        .child(div().w(px(12.)).flex().justify_center().child(if open { "▾" } else { "▸" }))
        .child(div().flex_1().child(title))
        .children(buttons)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.to_string(), cx)))
}

fn card(title: &str, content: gpui::AnyElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(theme::border())
        .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme::text_muted()).child(title.to_string()))
        .child(content)
}

fn tiny_button(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_1p5()
        .rounded_sm()
        .text_xs()
        .text_color(theme::text_muted())
        .cursor_pointer()
        .hover(|s| s.bg(theme::border()).text_color(theme::text()))
        .child(label)
        .on_click(on_click)
}

fn initial_badge(path: &Path, size: f32) -> impl IntoElement {
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_md()
        .bg(theme::chip_local().0)
        .border_1()
        .border_color(theme::chip_local().1)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.5))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::chip_local().2)
        .child(name(path).chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

fn tilde(p: &Path) -> String {
    let s = p.display().to_string();
    match crate::dirs::home().map(|h| h.display().to_string()) {
        Some(h) if s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.selection.begin_frame();
        div()
            .id("picker")
            .key_context("Picker")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::copy_text))
            // Clicking anywhere else drops the text selection; text stops the event first.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.selection.clear() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                if this.selection.drag_to(ev.position) {
                    cx.notify();
                }
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.selection.end_drag()))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.selection.end_drag()))
            .size_full()
            .flex()
            .bg(theme::bg())
            .text_color(theme::text())
            .child(
                div()
                    .w(px(280.))
                    .flex_shrink_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(theme::sidebar_bg())
                    .border_r_1()
                    .border_color(theme::border())
                    .child(self.render_sidebar_header(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_sidebar(cx))
                            .child(scrollbar::Scrollbar::vertical("picker-sb", self.sidebar_scroll.clone())),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .map(|d| match &self.bulk {
                        Some((panel, _)) => d.child(panel.clone()),
                        None => d
                            // Take focus from the search box so ⌘C copies the selected text.
                            .capture_any_mouse_down(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
                            .child(self.render_info(cx))
                            .child(scrollbar::Scrollbar::vertical("picker-info-sb", self.info_scroll.clone())),
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_fields() {
        let pkg = r#"{ "name": "demo-web", "version": "1.2.3", "scripts": { "dev": "nuxt dev", "build": "nuxt build" } }"#;
        assert_eq!(json_string(pkg, "name").as_deref(), Some("demo-web"));
        assert_eq!(json_object_keys(pkg, "scripts"), ["dev", "build"]);
        assert_eq!(toml_value("[package]\nname = \"gitnamoo\"\n", "name").as_deref(), Some("gitnamoo"));
        assert_eq!(yaml_value("name: app\ndescription: \"x\"\n", "description").as_deref(), Some("x"));
    }

    #[test]
    fn inline_markdown() {
        assert_eq!(inline("See **the** [docs](https://x.y) and `code`"), "See the docs and code");
        assert_eq!(inline("a [b] c"), "a [b] c");
    }
}

impl SelectHost for Picker {
    fn selection(&mut self) -> &mut Selection {
        &mut self.selection
    }
}
