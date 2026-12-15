//! Colours. Light theme, roughly in the spirit of a native macOS Git client.

use gpui::{Hsla, Rgba, rgb};

pub fn bg() -> Rgba { rgb(0xffffff) }
pub fn sidebar_bg() -> Rgba { rgb(0xf3f3f5) }
pub fn toolbar_bg() -> Rgba { rgb(0xebebee) }
pub fn border() -> Rgba { rgb(0xd8d8dc) }
pub fn text() -> Rgba { rgb(0x2e2e33) }
/// Navigation and header labels: quieter than body text.
pub fn text_soft() -> Rgba { rgb(0x55555c) }
pub fn text_muted() -> Rgba { rgb(0x8a8a90) }
pub fn selection() -> Rgba { rgb(0xd5e4ff) }
pub fn hover() -> Rgba { rgb(0xf0f4fb) }
pub fn text_selection() -> Rgba { rgb(0xb3d4ff) }
pub fn accent() -> Rgba { rgb(0x2f6fdf) }
pub fn danger() -> Rgba { rgb(0xc4314b) }

pub fn diff_added_bg() -> Rgba { rgb(0xe6f6e9) }
pub fn diff_removed_bg() -> Rgba { rgb(0xfdeaea) }
pub fn diff_hunk_bg() -> Rgba { rgb(0xeef1f8) }

pub fn label_local() -> Rgba { rgb(0xd9ecd9) }
pub fn label_remote() -> Rgba { rgb(0xdde6f5) }
pub fn label_tag() -> Rgba { rgb(0xf6ecd0) }
pub fn label_head() -> Rgba { rgb(0xf4d9d9) }

pub fn label_local_border() -> Rgba { rgb(0x8cc08c) }
pub fn label_remote_border() -> Rgba { rgb(0x9fb5e0) }
pub fn label_tag_border() -> Rgba { rgb(0xd6b65e) }
pub fn label_head_border() -> Rgba { rgb(0xd79a9a) }
pub fn label_local_fg() -> Rgba { rgb(0x2f6b2f) }
pub fn label_stash() -> Rgba { rgb(0xefe6fb) }
pub fn label_stash_border() -> Rgba { rgb(0xb79be0) }
pub fn label_stash_fg() -> Rgba { rgb(0x6a40a8) }
pub fn label_remote_fg() -> Rgba { rgb(0x34558f) }

/// Commits that are not part of the checked-out branch.
pub fn text_dim() -> Rgba { rgb(0xa3a3a9) }
pub fn text_dim_muted() -> Rgba { rgb(0xc0c0c5) }

const LANES: [u32; 8] = [0x2f6fdf, 0xd9480f, 0x2b8a3e, 0x9c36b5, 0xe67700, 0x0c8599, 0xc2255c, 0x5c940d];

pub fn lane(ix: u8) -> Hsla {
    rgb(LANES[ix as usize % LANES.len()]).into()
}

pub const MONO: &str = "Menlo";
