//! Colours: the "솔" (pine) theme, light and dark.
//!
//! Light: a warm hanji-white ground with ink text. Dark ("솔 밤"): the same
//! forest at night, a warm charcoal ground with paper-coloured text. Eight
//! low-chroma forest hues are used at fixed strengths so the graph, avatars
//! and ref chips read as one family:
//!   light: 50 chip fill · 200 chip border / avatar fill · 500 graph line
//!          700 change-status letter · 800 chip text / avatar letter
//!   dark:  800 chip fill / avatar fill · 700 chip border · NIGHT graph line
//!          and change letter · 200 chip text / avatar letter.
//!
//! Every colour function reads the active palette, chosen once per frame by
//! [`sync`] from the user's setting (system / light / dark).

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, Global, Hsla, Rgba, Window, WindowAppearance, rgb, rgba};

use crate::recent;

// ── Mode ───────────────────────────────────────────────────────────────────
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    System,
    Light,
    Dark,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::System, Mode::Light, Mode::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Mode::System => "시스템",
            Mode::Light => "라이트",
            Mode::Dark => "다크",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Mode::System => "system",
            Mode::Light => "light",
            Mode::Dark => "dark",
        }
    }
}

struct ModeSetting(Mode);
impl Global for ModeSetting {}

static DARK: AtomicBool = AtomicBool::new(false);

pub fn init(cx: &mut App) {
    let mode = match recent::load_layout().get("theme").map(String::as_str) {
        Some("light") => Mode::Light,
        Some("dark") => Mode::Dark,
        _ => Mode::System,
    };
    cx.set_global(ModeSetting(mode));
}

pub fn mode(cx: &App) -> Mode {
    cx.try_global::<ModeSetting>().map_or(Mode::System, |s| s.0)
}

pub fn set_mode(mode: Mode, cx: &mut App) {
    cx.set_global(ModeSetting(mode));
    recent::save_layout(&[("theme", mode.key().to_string())]);
    cx.refresh_windows();
}

/// Pick the palette for this frame (call at the top of the window's root render).
pub fn sync(window: &Window, cx: &App) {
    let dark = match mode(cx) {
        Mode::Light => false,
        Mode::Dark => true,
        Mode::System => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    };
    DARK.store(dark, Ordering::Relaxed);
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

fn pick(light: u32, dark: u32) -> Rgba {
    rgb(if is_dark() { dark } else { light })
}

// ── Ground and text ────────────────────────────────────────────────────────
pub fn bg() -> Rgba { pick(0xfbfbf8, 0x1c1e1b) }
pub fn sidebar_bg() -> Rgba { pick(0xf3f3ef, 0x222420) }
pub fn toolbar_bg() -> Rgba { pick(0xebece6, 0x282a26) }
pub fn border() -> Rgba { pick(0xd8d8d1, 0x393c36) }
pub fn text() -> Rgba { pick(0x272720, 0xe6e5de) }
/// Navigation and header labels: quieter than body text.
pub fn text_soft() -> Rgba { pick(0x53534c, 0xbebdb5) }
pub fn text_muted() -> Rgba { pick(0x6e6e68, 0x9b9a93) }
pub fn selection() -> Rgba { pick(0xd4e7d7, 0x2c4032) }
pub fn hover() -> Rgba { pick(0xebf3ec, 0x272d28) }
pub fn text_selection() -> Rgba { pick(0xbddac2, 0x3a5c43) }
/// Pine: buttons, focus, badges.
pub fn accent() -> Rgba { pick(0x2d583d, 0x76a582) }
/// Text on an accent fill.
pub fn on_accent() -> Rgba { pick(0xfbfbf8, 0x121611) }
/// 주토 (red ochre): destructive actions and deletions.
pub fn danger() -> Rgba { pick(0x914237, 0xd9806f) }
/// 송홧가루 (pine pollen): warnings.
pub fn warn_bg() -> Rgba { pick(0xf8edd8, 0x3a3120) }
pub fn warn_fg() -> Rgba { pick(0x876125, 0xe2b96c) }

/// Commits that are not part of the checked-out branch.
pub fn text_dim() -> Rgba { pick(0xa5a59f, 0x6f6e68) }
pub fn text_dim_muted() -> Rgba { pick(0xc1c1bd, 0x52524c) }

/// Dimmed backdrop behind dialogs.
pub fn overlay() -> Rgba { if is_dark() { rgba(0x0000006b) } else { rgba(0x27272026) } }
pub fn overlay_strong() -> Rgba { if is_dark() { rgba(0x00000080) } else { rgba(0x27272033) } }

// ── Code and diff ──────────────────────────────────────────────────────────
pub fn diff_added_bg() -> Rgba { pick(0xedf4ee, 0x1f3125) }
pub fn diff_removed_bg() -> Rgba { pick(0xfbeeeb, 0x3a2420) }
pub fn diff_hunk_bg() -> Rgba { pick(0xeef2f6, 0x212a32) }
/// Code view: lines changed after the shown commit.
pub fn diff_later_bg() -> Rgba { pick(0xf9f3e9, 0x332b1d) }
pub fn code_gutter_bg() -> Rgba { pick(0xf3f3ef, 0x222420) }
pub fn image_bg() -> Rgba { pick(0xf3f3ef, 0x222420) }

// ── The eight hues ─────────────────────────────────────────────────────────
// Steps: [50, 200, 500, 700, 800, NIGHT]. NIGHT is the line colour on the dark
// ground: the 500 hue lifted to the same lightness for every hue.
const PINE: [u32; 6] = [0xedf6ef, 0xcae0cd, 0x56805f, 0x34563b, 0x243f2a, 0x82ac8b]; // 솔잎
const INK_BLUE: [u32; 6] = [0xecf5fd, 0xc7dcef, 0x50799b, 0x30506c, 0x203b50, 0x80a5c6]; // 먹청
const RESIN: [u32; 6] = [0xf9f3e9, 0xe6d7c0, 0x8b6f44, 0x5f4925, 0x463518, 0xb59769]; // 송진
const BARK: [u32; 6] = [0xfcf1ec, 0xeed3c7, 0x976752, 0x684231, 0x4e2f22, 0xc2917b]; // 껍질
const MOSS: [u32; 6] = [0xf2f5ea, 0xd7ddc3, 0x717a4a, 0x4a522a, 0x363b1c, 0x9ea775]; // 이끼
const MIST: [u32; 6] = [0xe9f7f6, 0xc0e1e0, 0x3c8181, 0x1c5757, 0x104040, 0x70adad]; // 물안개
const AZALEA: [u32; 6] = [0xfbf0f6, 0xebd0de, 0x92647e, 0x654055, 0x4b2d3e, 0xbe91a9]; // 진달래
const DUSK: [u32; 6] = [0xf3f2fd, 0xd8d6ef, 0x746e9b, 0x4c476c, 0x373350, 0xa19bc8]; // 저녁

/// Warm and cool alternate so neighbouring lanes stay apart.
const HUES: [[u32; 6]; 8] = [PINE, RESIN, INK_BLUE, BARK, MIST, AZALEA, MOSS, DUSK];

// ── Commit graph ───────────────────────────────────────────────────────────
/// 먹 (ink): the checked-out branch's trunk. On the dark ground, 한지 (paper).
pub fn trunk() -> Hsla { pick(0x31342f, 0xd9d8d0).into() }

pub fn lane(ix: u8) -> Hsla {
    let h = HUES[ix as usize % HUES.len()];
    pick(h[2], h[5]).into()
}

// ── Author avatars: a fill with a letter of the same hue ───────────────────
pub fn avatar(hash: u32) -> (Rgba, Rgba) {
    let h = HUES[hash as usize % HUES.len()];
    (pick(h[1], h[4]), pick(h[4], h[1]))
}

// ── Ref chips: (fill, border, text) ────────────────────────────────────────
fn chip(h: [u32; 6]) -> (Rgba, Rgba, Rgba) { (pick(h[0], h[4]), pick(h[1], h[3]), pick(h[4], h[1])) }
pub fn chip_local() -> (Rgba, Rgba, Rgba) { chip(PINE) }
pub fn chip_remote() -> (Rgba, Rgba, Rgba) { chip(INK_BLUE) }
pub fn chip_tag() -> (Rgba, Rgba, Rgba) { chip(RESIN) }
pub fn chip_head() -> (Rgba, Rgba, Rgba) { chip(BARK) }
pub fn chip_stash() -> (Rgba, Rgba, Rgba) { chip(DUSK) }

// ── Change status letters ──────────────────────────────────────────────────
pub fn change_added() -> Rgba { pick(PINE[3], PINE[5]) }
pub fn change_modified() -> Rgba { pick(RESIN[3], RESIN[5]) }
pub fn change_renamed() -> Rgba { pick(INK_BLUE[3], INK_BLUE[5]) }

pub const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "DejaVu Sans Mono"
};
