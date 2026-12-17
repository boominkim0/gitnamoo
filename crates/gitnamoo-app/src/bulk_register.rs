//! "저장소 등록": find every repository under the work folders in the
//! background and register them all at once; pick several and open them as tabs.
//!
//! A child module of `picker` (shares its row and card helpers).

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gitnamoo_core::scan::{self, Progress, RepoKind};
use gpui::ScrollHandle;

use super::*;

const DEPTH_DEFAULT: usize = 4;
const DEPTH_RANGE: (usize, usize) = (1, 8);

pub enum BulkEvent {
    Open(Vec<PathBuf>),
    /// Work folders were added or removed here.
    FoldersChanged,
    /// The registered list changed.
    Registered,
}

#[derive(Clone)]
pub struct Registered {
    pub path: PathBuf,
    pub kind: RepoKind,
}

// ---------------------------------------------------------------- storage

fn store() -> Option<PathBuf> {
    crate::dirs::data().map(|d| d.join("registered.txt"))
}

fn kind_key(k: RepoKind) -> &'static str {
    match k {
        RepoKind::Normal => "normal",
        RepoKind::Worktree => "worktree",
        RepoKind::Bare => "bare",
    }
}

/// Registered repositories that still exist, sorted by name.
pub fn registered() -> Vec<Registered> {
    let text = store().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    parse_registered(&text).into_iter().filter(|r| r.path.exists()).collect()
}

fn parse_registered(text: &str) -> Vec<Registered> {
    text.lines()
        .filter_map(|l| {
            let (k, p) = l.split_once('\t')?;
            let kind = match k {
                "worktree" => RepoKind::Worktree,
                "bare" => RepoKind::Bare,
                _ => RepoKind::Normal,
            };
            Some(Registered { path: PathBuf::from(p), kind })
        })
        .collect()
}

fn save_registered(list: &[Registered]) {
    let Some(p) = store() else { return };
    let lines: Vec<String> = list.iter().map(|r| format!("{}\t{}", kind_key(r.kind), r.path.display())).collect();
    if let Some(d) = p.parent()
        && std::fs::create_dir_all(d).is_ok()
    {
        let _ = std::fs::write(p, lines.join("\n"));
    }
}

/// Add `found` to `list` (no duplicates); returns how many were new.
fn merge(list: &mut Vec<Registered>, found: Vec<scan::Found>) -> usize {
    let known: HashSet<PathBuf> = list.iter().map(|r| r.path.clone()).collect();
    let before = list.len();
    list.extend(found.into_iter().filter(|f| !known.contains(&f.path)).map(|f| Registered { path: f.path, kind: f.kind }));
    list.sort_by_key(|r| (name(&r.path).to_lowercase(), r.path.clone()));
    list.len() - before
}

/// Paths that can be opened as tabs (bare repositories have no files to show).
pub fn openable_paths() -> Vec<PathBuf> {
    registered().into_iter().filter(|r| r.kind != RepoKind::Bare).map(|r| r.path).collect()
}

/// Common repository folders in the home folder not yet used as work folders.
pub fn suggestions(folders: &[PathBuf]) -> Vec<PathBuf> {
    let Some(home) = crate::dirs::home() else { return Vec::new() };
    scan::suggested_roots(&home).into_iter().filter(|p| !folders.contains(p)).collect()
}

// ------------------------------------------------------------------ panel

pub struct BulkPanel {
    folders: Vec<PathBuf>,
    depth: usize,
    progress: Option<Arc<Progress>>,
    registered: Vec<Registered>,
    checked: HashSet<PathBuf>,
    scroll: ScrollHandle,
}

impl EventEmitter<BulkEvent> for BulkPanel {}

impl BulkPanel {
    pub fn new(_: &mut Context<Self>) -> Self {
        let depth = recent::load_layout()
            .get("scan_depth")
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEPTH_DEFAULT)
            .clamp(DEPTH_RANGE.0, DEPTH_RANGE.1);
        Self {
            folders: recent::work_folders(),
            depth,
            progress: None,
            registered: registered(),
            checked: HashSet::new(),
            scroll: ScrollHandle::new(),
        }
    }

    fn set_folders(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        recent::set_work_folders(&folders);
        self.folders = folders;
        cx.emit(BulkEvent::FoldersChanged);
        cx.notify();
    }

    fn add_folders(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut folders = self.folders.clone();
        for p in paths {
            if !folders.contains(&p) {
                folders.push(p);
            }
        }
        self.set_folders(folders, cx);
    }

    fn choose_folders(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("작업 폴더로 추가".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |this, cx| this.add_folders(paths, cx)).ok();
            }
        })
        .detach();
    }

    /// "저장소 폴더 선택…": pick repository folders outside the work folders and register them.
    fn add_repos(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("등록".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            this.update(cx, |this, cx| {
                let picked = paths.len();
                let found: Vec<scan::Found> =
                    paths.into_iter().filter_map(|p| scan::classify(&p).map(|kind| scan::Found { path: p, kind })).collect();
                let repos = found.len();
                let mut list = registered();
                let new = merge(&mut list, found);
                save_registered(&list);
                this.registered = list;
                let text = match (repos, new) {
                    (0, _) => "고른 폴더가 Git 저장소가 아닙니다.".to_string(),
                    (_, 0) => "이미 등록한 저장소입니다.".to_string(),
                    _ if repos < picked => format!("저장소 {new}개를 등록했습니다. Git 저장소가 아닌 폴더 {}개는 뺐습니다.", picked - repos),
                    _ => format!("저장소 {new}개를 등록했습니다."),
                };
                crate::notices::push(if repos == 0 { crate::notices::Kind::Error } else { crate::notices::Kind::Info }, text, None, cx);
                cx.emit(BulkEvent::Registered);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.depth = depth.clamp(DEPTH_RANGE.0, DEPTH_RANGE.1);
        recent::save_layout(&[("scan_depth", self.depth.to_string())]);
        cx.notify();
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        if self.progress.is_some() || self.folders.is_empty() {
            return;
        }
        let progress = Arc::new(Progress::default());
        self.progress = Some(progress.clone());
        cx.notify();
        let (roots, depth) = (self.folders.clone(), self.depth);
        // Redraw the counters while searching.
        let ticker = progress.clone();
        cx.spawn(async move |this, cx| {
            while Arc::strong_count(&ticker) > 1 {
                cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let p = progress.clone();
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { scan::find_repos(&roots, depth, &p) }).await;
            let cancelled = progress.cancel.load(Ordering::Relaxed);
            drop(progress);
            this.update(cx, |this, cx| {
                this.progress = None;
                let total = found.len();
                let mut list = registered();
                let new = merge(&mut list, found);
                save_registered(&list);
                this.registered = list;
                let text = if cancelled {
                    format!("찾기를 멈췄습니다. 그때까지 찾은 저장소 {total}개를 등록했습니다(새로 {new}개).")
                } else if total == 0 {
                    "저장소를 찾지 못했습니다. 작업 폴더나 찾을 깊이를 바꿔 보세요.".to_string()
                } else {
                    format!("저장소 {total}개를 찾아 등록했습니다(새로 {new}개).")
                };
                crate::notices::push(if total == 0 { crate::notices::Kind::Error } else { crate::notices::Kind::Info }, text, None, cx);
                cx.emit(BulkEvent::Registered);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.progress {
            p.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    fn toggle_check(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.checked.remove(&path) {
            self.checked.insert(path);
        }
        cx.notify();
    }

    /// Checked paths in list order.
    fn checked_paths(&self) -> Vec<PathBuf> {
        self.registered.iter().filter(|r| self.checked.contains(&r.path)).map(|r| r.path.clone()).collect()
    }

    fn forget_checked(&mut self, cx: &mut Context<Self>) {
        self.registered.retain(|r| !self.checked.contains(&r.path));
        self.checked.clear();
        save_registered(&self.registered);
        cx.emit(BulkEvent::Registered);
        cx.notify();
    }

    fn render_folders(&self, cx: &mut Context<Self>) -> AnyElement {
        let scanning = self.progress.is_some();
        let mut col = div().flex().flex_col().gap_2().text_sm();
        if self.folders.is_empty() {
            col = col.child(div().text_color(theme::text_muted()).child("찾을 작업 폴더가 없습니다. 아래에서 폴더를 추가합니다."));
        }
        for (i, f) in self.folders.iter().enumerate() {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(svg_icon(crate::icons::FOLDER))
                    .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).child(tilde(f)))
                    .when(!scanning, |d| {
                        d.child(tiny_button_owned(
                            SharedString::from(format!("bulk-remove-{i}")),
                            "목록에서 빼기",
                            cx.listener(move |this, _, _, cx| {
                                let mut folders = this.folders.clone();
                                if i < folders.len() {
                                    folders.remove(i);
                                    this.set_folders(folders, cx);
                                }
                            }),
                        ))
                    }),
            );
        }
        let suggestions = suggestions(&self.folders);
        if !suggestions.is_empty() && !scanning {
            let mut chips = div().flex().flex_wrap().gap_2();
            for (i, s) in suggestions.iter().enumerate() {
                let p = s.clone();
                chips = chips.child(
                    div()
                        .id(("bulk-suggest", i))
                        .px_2()
                        .py(px(2.))
                        .rounded_md()
                        .border_1()
                        .border_dashed()
                        .border_color(theme::border())
                        .font_family(theme::MONO)
                        .text_xs()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::hover()))
                        .child(format!("+ {}", tilde(s)))
                        .on_click(cx.listener(move |this, _, _, cx| this.add_folders(vec![p.clone()], cx))),
                );
            }
            let all = suggestions.clone();
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pt_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(theme::text_muted()).child("저장소를 자주 두는 폴더가 있습니다. 눌러서 추가합니다."))
                            .child(tiny_button_owned(
                                "bulk-suggest-all".into(),
                                "모두 추가",
                                cx.listener(move |this, _, _, cx| this.add_folders(all.clone(), cx)),
                            )),
                    )
                    .child(chips),
            );
        }
        let depth = self.depth;
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .pt_1()
                .when(!scanning, |d| d.child(button("bulk-add-folder", "폴더 추가…", false, cx.listener(|this, _, _, cx| this.choose_folders(cx)))))
                .child(div().flex_1())
                .child(div().text_xs().text_color(theme::text_muted()).child("찾을 깊이"))
                .child(button("bulk-depth-down", "−", false, cx.listener(move |this, _, _, cx| this.set_depth(depth.saturating_sub(1), cx))))
                .child(div().w(px(18.)).flex().justify_center().child(depth.to_string()))
                .child(button("bulk-depth-up", "+", false, cx.listener(move |this, _, _, cx| this.set_depth(depth + 1, cx)))),
        );
        col = col.child(div().text_xs().text_color(theme::text_dim()).child(format!(
            "각 폴더 아래 {depth}단계까지 찾습니다. 숨김 폴더와 node_modules·target·build·Pods 같은 폴더는 건너뜁니다."
        )));
        col = col.child(div().h(px(1.)).my_1().bg(theme::border())).child(self.render_scan_bar(cx));
        col.into_any_element()
    }

    fn render_scan_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let bar = div().flex().items_center().gap_3().text_sm();
        match &self.progress {
            Some(p) => {
                let folders = p.folders.load(Ordering::Relaxed);
                let found = p.found.load(Ordering::Relaxed);
                let stopping = p.cancel.load(Ordering::Relaxed);
                bar.child(div().flex_1().text_color(theme::text_soft()).child(if stopping {
                    "멈추는 중…".to_string()
                } else {
                    format!("찾는 중… 폴더 {folders}개 확인, 저장소 {found}개 발견")
                }))
                .child(button("bulk-cancel", "취소", false, cx.listener(|this, _, _, cx| this.cancel_scan(cx))))
                .into_any_element()
            }
            None => bar
                .child(div().flex_1().text_xs().text_color(theme::text_muted()).child(if self.folders.is_empty() {
                    "작업 폴더를 먼저 추가합니다."
                } else {
                    "이미 등록한 저장소는 그대로 두고 새로 찾은 것만 더합니다."
                }))
                .child(button("bulk-start", "찾아서 등록", false, cx.listener(|this, _, _, cx| this.start_scan(cx))))
                .into_any_element(),
        }
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let n_checked = self.checked.len();
        let openable: Vec<PathBuf> =
            self.registered.iter().filter(|r| r.kind != RepoKind::Bare).map(|r| r.path.clone()).collect();
        let all = openable.clone();
        let mut header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(tiny_button_owned("bulk-check-all".into(), "모두 선택", cx.listener(move |this, _, _, cx| {
                this.checked = all.iter().cloned().collect();
                cx.notify();
            })))
            .child(tiny_button_owned("bulk-check-none".into(), "선택 해제", cx.listener(|this, _, _, cx| {
                this.checked.clear();
                cx.notify();
            })))
            .child(div().flex_1());
        if n_checked > 0 {
            header = header
                .child(button("bulk-forget", "목록에서 빼기", false, cx.listener(|this, _, _, cx| this.forget_checked(cx))))
                .child(button(
                    "bulk-open",
                    &format!("탭으로 열기 ({n_checked})"),
                    true,
                    cx.listener(|this, _, _, cx| {
                        let paths = this.checked_paths();
                        if !paths.is_empty() {
                            cx.emit(BulkEvent::Open(paths));
                        }
                    }),
                ));
        }
        let mut rows = div().flex().flex_col().gap_px().pt_2();
        if self.registered.is_empty() {
            rows = rows.child(div().text_sm().text_color(theme::text_muted()).child("아직 등록한 저장소가 없습니다."));
        }
        for (i, r) in self.registered.iter().enumerate() {
            let bare = r.kind == RepoKind::Bare;
            let checked = self.checked.contains(&r.path);
            let p = r.path.clone();
            rows = rows.child(
                div()
                    .id(("bulk-row", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(4.))
                    .rounded_md()
                    .text_sm()
                    .when(!bare, |d| d.cursor_pointer().hover(|s| s.bg(theme::hover())))
                    .when(bare, |d| d.opacity(0.6))
                    .child(checkbox(checked, bare))
                    .child(initial_badge(&r.path, 20.))
                    .child(div().flex_shrink_0().child(name(&r.path)))
                    .when(r.kind == RepoKind::Worktree, |d| d.child(kind_tag("워크트리")))
                    .when(bare, |d| d.child(kind_tag("bare 저장소 · 열 수 없음")))
                    .child(div().flex_1().min_w_0().truncate().text_xs().font_family(theme::MONO).text_color(theme::text_muted()).child(tilde(&r.path)))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if bare {
                            return;
                        }
                        if ev.click_count() >= 2 {
                            cx.emit(BulkEvent::Open(vec![p.clone()]));
                        } else {
                            this.toggle_check(p.clone(), cx);
                        }
                    })),
            );
        }
        div().flex().flex_col().child(header).child(rows).into_any_element()
    }
}

impl Render for BulkPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.registered.len();
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("bulk-panel")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("저장소 등록"))
                            .child(div().text_sm().text_color(theme::text_muted()).child(
                                "등록한 저장소는 새 탭 왼쪽 '등록한 저장소'와 검색에 나와 바로 열 수 있습니다.",
                            )),
                    )
                    .child(section(
                        "1",
                        "저장소 직접 고르기",
                        "저장소 폴더를 직접 골라 등록합니다. 여러 개를 한꺼번에 고를 수 있습니다.",
                        div()
                            .flex()
                            .child(button("bulk-add-one", "저장소 폴더 선택…", true, cx.listener(|this, _, _, cx| this.add_repos(cx))))
                            .into_any_element(),
                    ))
                    .child(section(
                        "2",
                        "작업 폴더에서 찾기",
                        "저장소가 많다면 모아 둔 폴더(예: ~/workspace)를 넣어 그 아래 Git 저장소를 모두 찾아 한 번에 등록합니다.",
                        self.render_folders(cx),
                    ))
                    .child(section(
                        "",
                        &format!("등록한 저장소 {count}"),
                        "골라서 탭으로 열거나 목록에서 뺍니다. 두 번 누르면 바로 열립니다.",
                        self.render_list(cx),
                    )),
            )
            .child(scrollbar::Scrollbar::vertical("bulk-sb", self.scroll.clone()))
    }
}

// ---------------------------------------------------------------- widgets

/// A titled block of the panel: an optional step number, title, one-line help, content.
fn section(step: &str, title: &str, help: &str, content: AnyElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .flex()
                .items_start()
                .gap_3()
                .when(!step.is_empty(), |d| {
                    d.child(
                        div()
                            .size(px(22.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(theme::selection())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::accent())
                            .child(step.to_string()),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                        .child(div().text_xs().text_color(theme::text_muted()).whitespace_normal().child(help.to_string())),
                ),
        )
        .child(content)
}

fn button(
    id: &'static str,
    label: &str,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .px_3()
        .py(px(4.))
        .rounded_md()
        .text_sm()
        .border_1()
        .cursor_pointer()
        .when(primary, |d| d.bg(theme::accent()).border_color(theme::accent()).text_color(theme::on_accent()))
        .when(!primary, |d| d.bg(theme::bg()).border_color(theme::border()).text_color(theme::text()))
        .hover(|s| s.opacity(0.85))
        .child(label.to_string())
        .on_click(on_click)
}

fn tiny_button_owned(
    id: SharedString,
    label: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_shrink_0()
        .px_1p5()
        .rounded_sm()
        .text_xs()
        .text_color(theme::text_muted())
        .cursor_pointer()
        .hover(|s| s.bg(theme::border()).text_color(theme::text()))
        .child(label)
        .on_click(on_click)
}

fn checkbox(checked: bool, disabled: bool) -> impl IntoElement {
    div()
        .size(px(14.))
        .flex_shrink_0()
        .rounded_sm()
        .border_1()
        .border_color(if checked { theme::accent() } else { theme::border() })
        .when(checked, |d| d.bg(theme::accent()))
        .when(disabled, |d| d.bg(theme::toolbar_bg()))
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::on_accent())
        .text_xs()
        .child(if checked { "✓" } else { "" })
}

fn kind_tag(text: &'static str) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded(px(3.))
        .border_1()
        .border_color(theme::border())
        .text_size(px(10.))
        .text_color(theme::text_muted())
        .child(text)
}

fn svg_icon(path: &'static str) -> impl IntoElement {
    gpui::svg().path(path).size(px(14.)).flex_shrink_0().text_color(theme::text_muted())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_roundtrip_and_merge() {
        let text = "normal\t/a/app\nworktree\t/a/app-task\nbare\t/srv/x.git\nbroken line";
        let mut list = parse_registered(text);
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].kind, RepoKind::Worktree);
        let found = vec![
            scan::Found { path: "/a/app".into(), kind: RepoKind::Normal },
            scan::Found { path: "/b/zeta".into(), kind: RepoKind::Normal },
        ];
        assert_eq!(merge(&mut list, found), 1);
        assert_eq!(list.len(), 4);
        assert_eq!(list.last().map(|r| r.path.clone()), Some(PathBuf::from("/b/zeta")));
    }
}
