//! gitnamoo — a lightweight native Git client (macOS, Windows).

// No console window behind the app on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

/// A shortcut with the platform's main modifier: `sec!("c")` is ⌘C on macOS
/// and Ctrl+C on Windows and Linux. (Defined before the modules that use it.)
macro_rules! sec {
    ($key:literal) => {
        if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
    };
}

mod agents_settings;
mod avatars;
mod changes;
mod code_view;
mod commit_tab;
mod dirs;
mod file_tools;
mod filetree;
mod graph_paint;
mod help_content;
mod help_view;
mod input;
mod modal;
mod notices;
mod icons;
mod image_view;
mod picker;
mod recent;
mod scrollbar;
mod selection;
mod terminal;
mod terminal_panel;
mod theme;
mod update_check;
mod tour_steps;
mod tour_view;
mod view;
mod workspace;

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds,
    WindowOptions, actions, point, prelude::*, px, size,
};
use gpui_platform::application;

actions!(
    gitnamoo,
    [SelectPrev, SelectNext, OpenRepo, Refresh, Fetch, Pull, Push, Stash, Quit, NewTab, CloseTab, NextTab, PrevTab, ShowChanges, ShowCommits, ToggleSidebar, CopyText, ToggleGravatar, ToggleTerminal, OpenSettings, CloseSettings, SelectTab1, SelectTab2, SelectTab3, SelectTab4, SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9]
);

fn main() {
    // Started by git/ssh to ask for a password (GIT_ASKPASS / SSH_ASKPASS):
    // answer and exit before anything else.
    if let Some(code) = gitnamoo_core::askpass::run_if_requested() {
        std::process::exit(code);
    }
    if let Ok(exe) = std::env::current_exe() {
        gitnamoo_core::askpass::set_program(exe);
    }
    // A path argument opens just that repository; otherwise restore the last tabs.
    // `gitnamoo --code <repo> <commit> <file> [diff|split|before|after|current]`
    // opens one file of a commit in a code tab.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = (args.first().map(String::as_str) == Some("--code")).then(|| code_view::spec_from_args(&args[1..]));
    let code = match code {
        Some(Ok(c)) => Some(c),
        Some(Err(e)) => {
            eprintln!("gitnamoo --code: {e:#}");
            std::process::exit(2);
        }
        None => None,
    };
    let (paths, active): (Vec<PathBuf>, usize) = match (&code, std::env::args_os().nth(1)) {
        (Some(_), _) => (Vec::new(), 0),
        (None, Some(p)) => (vec![PathBuf::from(p)], 0),
        (None, None) => recent::load_session(),
    };

    application().with_assets(icons::Assets).run(move |cx: &mut App| {
        theme::init(cx);
        filetree::init(cx);
        avatars::init(cx);
        update_check::init(cx);
        notices::init(cx);
        code_view::init(cx);
        cx.on_action(|_: &ToggleGravatar, cx| avatars::toggle(cx));
        cx.bind_keys(input::key_bindings());
        cx.bind_keys(terminal::key_bindings());
        cx.bind_keys(changes::key_bindings());
        cx.bind_keys(code_view::key_bindings());
        cx.bind_keys(help_view::key_bindings());
        cx.bind_keys(tour_view::key_bindings());
        cx.bind_keys(view::history_search::key_bindings());
        cx.bind_keys([
            // 작업사항 (⌘1~⌘9 go to tabs).
            KeyBinding::new(sec!("shift-c"), ShowChanges, None),
            KeyBinding::new(sec!("1"), SelectTab1, None),
            KeyBinding::new(sec!("2"), SelectTab2, None),
            KeyBinding::new(sec!("3"), SelectTab3, None),
            KeyBinding::new(sec!("4"), SelectTab4, None),
            KeyBinding::new(sec!("5"), SelectTab5, None),
            KeyBinding::new(sec!("6"), SelectTab6, None),
            KeyBinding::new(sec!("7"), SelectTab7, None),
            KeyBinding::new(sec!("8"), SelectTab8, None),
            KeyBinding::new(sec!("9"), SelectTab9, None),
            KeyBinding::new(sec!(","), OpenSettings, None),
            KeyBinding::new("escape", CloseSettings, Some("Settings")),
            // Esc that no view inside used (e.g. the notice list is open).
            KeyBinding::new("escape", CloseSettings, Some("Workspace")),
            KeyBinding::new("ctrl-cmd-s", ToggleSidebar, None),
            KeyBinding::new("ctrl-`", ToggleTerminal, None),
            // ⌃` becomes ⌃₩ with the Korean input source, so also bind ⌘J.
            KeyBinding::new(sec!("j"), ToggleTerminal, None),
            KeyBinding::new(sec!("c"), CopyText, Some("RepoView")),
            KeyBinding::new(sec!("c"), CopyText, Some("Picker")),
            KeyBinding::new(sec!("c"), CopyText, Some("CommitTab")),
            KeyBinding::new("up", SelectPrev, Some("RepoView")),
            KeyBinding::new("down", SelectNext, Some("RepoView")),
            KeyBinding::new(sec!("o"), OpenRepo, None),
            KeyBinding::new(sec!("r"), Refresh, None),
            KeyBinding::new(sec!("shift-f"), Fetch, None),
            KeyBinding::new(sec!("shift-l"), Pull, None),
            KeyBinding::new(sec!("shift-p"), Push, None),
            KeyBinding::new(sec!("shift-s"), Stash, None),
            KeyBinding::new(sec!("q"), Quit, None),
            KeyBinding::new(sec!("t"), NewTab, None),
            KeyBinding::new(sec!("w"), CloseTab, None),
            KeyBinding::new(sec!("shift-]"), NextTab, None),
            KeyBinding::new(sec!("shift-["), PrevTab, None),
            KeyBinding::new("ctrl-tab", NextTab, None),
            KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([
            Menu { name: "gitnamoo".into(), items: vec![MenuItem::action("설정…", OpenSettings), MenuItem::separator(), MenuItem::action("gitnamoo 종료", Quit)], disabled: false },
            Menu {
                name: "저장소".into(),
                items: vec![
                    MenuItem::action("새 탭", NewTab),
                    MenuItem::action("열기…", OpenRepo),
                    MenuItem::action("탭 닫기", CloseTab),
                    MenuItem::separator(),
                    MenuItem::action("새로고침", Refresh),
                    MenuItem::action("사이드바 보기/숨기기", ToggleSidebar),
                    MenuItem::action("터미널 보기/숨기기", ToggleTerminal),
                    MenuItem::action("커밋 검색", view::history_search::FindCommits),
                    MenuItem::action("작업 기록 (Reflog)", view::history_search::ShowReflog),
                    MenuItem::action("Gravatar 프로필 사진 켜기/끄기", ToggleGravatar),
                    MenuItem::separator(),
                    MenuItem::action("최신화 (Fetch)", Fetch),
                    MenuItem::action("받기 (Pull)", Pull),
                    MenuItem::action("올리기 (Push)", Push),
                    MenuItem::action("임시저장 (Stash)", Stash),
                ],
                disabled: false,
            },
            Menu {
                name: "도움말".into(),
                items: vec![
                    MenuItem::action("gitnamoo 설명서", help_view::ShowHelp),
                    MenuItem::action("튜토리얼 다시 보기", help_view::StartTour),
                ],
                disabled: false,
            },
        ]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // Tabs live in the titlebar: let the app (not AppKit) decide where a
                // drag moves the window, so dragging a tab reorders it instead.
                // Empty tab-bar space still moves/zooms the window (workspace.rs).
                app_owns_titlebar_drag: true,
                // macOS: tabs share the title bar with the traffic lights.
                // Elsewhere: keep the system title bar (and its window buttons).
                titlebar: Some(TitlebarOptions {
                    title: Some("gitnamoo".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: cfg!(target_os = "macos").then(|| point(px(14.), px(12.))),
                }),
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let mut ws = workspace::Workspace::new(paths, active, window, cx);
                    if let Some((spec, mode)) = code {
                        ws.open_code(spec, mode, window, cx);
                    }
                    ws
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
