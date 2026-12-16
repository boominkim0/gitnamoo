//! First-run tour: the steps, their progress, and where the card goes.
//!
//! Pure data and maths so it can be unit-tested; `tour_view.rs` draws it.

use crate::help_content::Screen;

/// Layout key that marks the tour as seen (see `recent::save_layout`).
pub const DONE_KEY: &str = "tour_done";

/// One coach mark.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    /// Anchor id (`tour_view::anchor`) to spotlight; `None` centres the card.
    pub target: Option<&'static str>,
    pub title: &'static str,
    pub body: &'static str,
    /// Screen to show while this step is on (e.g. 작업사항 for the commit step).
    pub screen: Option<Screen>,
    /// `false` hides the step until its feature ships.
    pub available: bool,
    /// Shown only while an AI tool is chosen (its button is hidden otherwise).
    pub needs_ai: bool,
}

const fn step(target: &'static str, title: &'static str, body: &'static str, screen: Option<Screen>) -> Step {
    Step { target: Some(target), title, body, screen, available: true, needs_ai: false }
}

pub const STEPS: &[Step] = &[
    step(
        "sync-buttons",
        "도구 막대",
        "최신화는 원격의 새 소식만 가져오고, 받기는 원격 커밋을 내 브랜치에 합칩니다. 올리기는 내 커밋을 원격에 올리고, 임시저장은 하던 작업을 잠시 치워 둡니다.",
        Some(Screen::Commits),
    ),
    step(
        "nav",
        "작업사항과 커밋들",
        "작업사항은 아직 커밋하지 않은 변경을, 커밋들은 커밋 그래프를 보여 줍니다. 숫자는 바뀐 파일 개수입니다.",
        Some(Screen::Commits),
    ),
    step(
        "branches",
        "브랜치 목록",
        "브랜치를 한 번 누르면 그 커밋으로 이동하고, 두 번 누르면 그 브랜치로 체크아웃합니다. 오른쪽 클릭하면 병합·리베이스·삭제 같은 메뉴가 나옵니다.",
        Some(Screen::Commits),
    ),
    step(
        "main",
        "커밋 그래프와 정보 칸",
        "지금 브랜치는 먹색 줄기로 그려집니다. 커밋을 누르면 아래 정보 칸에 메시지와 바뀐 파일, 코드가 나옵니다.",
        Some(Screen::Commits),
    ),
    step(
        "history-tools",
        "커밋 검색과 작업 기록",
        "⌘F(Windows는 Ctrl+F)로 메시지·작성자·해시나 path:파일경로로 커밋을 찾습니다. 작업 기록 버튼에서는 브랜치가 옮겨 다닌 기록을 보고 그 시점으로 되돌아갈 수 있습니다.",
        Some(Screen::Commits),
    ),
    step(
        "main",
        "준비하고 커밋하기",
        "작업사항에서 커밋에 넣을 파일의 \"준비\"를 누르고, 아래에 메시지를 적은 뒤 \"커밋\"을 누릅니다. 준비됨에 있는 파일만 커밋에 들어갑니다.",
        Some(Screen::Changes),
    ),
    Step {
        needs_ai: true,
        ..step(
            "ai-message",
            "AI로 메시지 쓰기",
            "파일을 준비한 뒤 이 버튼을 누르면 AI 도구가 준비된 변경을 읽고 커밋 메시지 초안을 채웁니다. 확인하고 고친 뒤 커밋합니다. 쓸 도구는 설정에서 고릅니다.",
            Some(Screen::Changes),
        )
    },
    step(
        "terminal-button",
        "터미널",
        "저장소 폴더에서 열리는 터미널입니다. 앱에 없는 Git 명령도 여기서 실행할 수 있습니다. 단축키는 ⌘J(Windows는 Ctrl+J)입니다.",
        Some(Screen::Commits),
    ),
    step(
        "settings-button",
        "설정과 도움말",
        "톱니 버튼에서 테마를 고르고 버전을 확인합니다. 도구 막대 오른쪽 끝의 도움말 버튼(⌘/ 또는 F1)에서 설명서를 읽거나 이 튜토리얼을 다시 볼 수 있습니다.",
        None,
    ),
];

/// The steps that are shown.
pub fn steps() -> Vec<&'static Step> {
    steps_for(crate::ai_config::enabled())
}

/// The shown steps, with or without the AI steps.
fn steps_for(ai: bool) -> Vec<&'static Step> {
    STEPS.iter().filter(|s| s.available && (ai || !s.needs_ai)).collect()
}

/// Where the tour is. `None` from `next` means it finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub index: usize,
    pub len: usize,
}

impl Progress {
    pub fn new(len: usize) -> Option<Self> {
        (len > 0).then_some(Self { index: 0, len })
    }

    pub fn is_last(self) -> bool {
        self.index + 1 >= self.len
    }

    pub fn is_first(self) -> bool {
        self.index == 0
    }

    /// The next step, or `None` when this was the last one.
    pub fn next(self) -> Option<Self> {
        (!self.is_last()).then_some(Self { index: self.index + 1, ..self })
    }

    /// The previous step (stays on the first).
    pub fn prev(self) -> Self {
        Self { index: self.index.saturating_sub(1), ..self }
    }

    /// "3 / 7"
    pub fn label(self) -> String {
        format!("{} / {}", self.index + 1, self.len)
    }
}

/// Whether the tour should start by itself (a repository is open and it was never finished).
pub fn should_auto_start(layout_value: Option<&str>, repo_open: bool) -> bool {
    repo_open && layout_value != Some("1")
}

/// A rectangle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    /// Grown by `pad` on every side and clipped to the `win` area.
    pub fn padded_within(self, pad: f32, win: (f32, f32)) -> Rect {
        let x = (self.x - pad).max(0.);
        let y = (self.y - pad).max(0.);
        let r = (self.right() + pad).min(win.0);
        let b = (self.bottom() + pad).min(win.1);
        Rect { x, y, w: (r - x).max(0.), h: (b - y).max(0.) }
    }
}

const GAP: f32 = 14.;
const MARGIN: f32 = 12.;

/// Top-left of a `card` (w, h) next to `target` inside a window of `win` (w, h):
/// below if it fits, else above, right, left; otherwise centred. Always inside the window.
pub fn card_origin(target: Option<Rect>, card: (f32, f32), win: (f32, f32)) -> (f32, f32) {
    let clamp_x = |x: f32| x.min(win.0 - card.0 - MARGIN).max(MARGIN);
    let clamp_y = |y: f32| y.min(win.1 - card.1 - MARGIN).max(MARGIN);
    let centre = ((win.0 - card.0) / 2., (win.1 - card.1) / 2.);
    let Some(t) = target else { return (centre.0.max(MARGIN), centre.1.max(MARGIN)) };
    // A target that covers most of the window: keep the card centred on it.
    if t.w > win.0 * 0.6 && t.h > win.1 * 0.5 {
        return (clamp_x(t.x + (t.w - card.0) / 2.), clamp_y(t.y + (t.h - card.1) / 2.));
    }
    if t.bottom() + GAP + card.1 + MARGIN <= win.1 {
        return (clamp_x(t.x), t.bottom() + GAP);
    }
    if t.y - GAP - card.1 >= MARGIN {
        return (clamp_x(t.x), t.y - GAP - card.1);
    }
    if t.right() + GAP + card.0 + MARGIN <= win.0 {
        return (t.right() + GAP, clamp_y(t.y));
    }
    if t.x - GAP - card.0 >= MARGIN {
        return (t.x - GAP - card.0, clamp_y(t.y));
    }
    (clamp_x(centre.0), clamp_y(centre.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_cover_the_tour() {
        let titles: Vec<&str> = steps_for(true).iter().map(|s| s.title).collect();
        assert_eq!(titles.len(), 9);
        assert_eq!(titles[0], "도구 막대");
        assert_eq!(*titles.last().unwrap(), "설정과 도움말");
        // New feature steps sit right after the screen they belong to.
        let at = |t: &str| titles.iter().position(|x| *x == t).unwrap();
        assert_eq!(at("커밋 검색과 작업 기록"), at("커밋 그래프와 정보 칸") + 1);
        assert_eq!(at("AI로 메시지 쓰기"), at("준비하고 커밋하기") + 1);
        // Without an AI tool the AI step is skipped.
        let plain: Vec<&str> = steps_for(false).iter().map(|s| s.title).collect();
        assert_eq!(plain.len(), 8);
        assert!(!plain.contains(&"AI로 메시지 쓰기"));
        assert!(steps_for(true).iter().any(|s| s.screen == Some(Screen::Changes)));
        // Each step is a short card.
        assert!(STEPS.iter().all(|s| !s.body.is_empty() && s.body.chars().count() < 160));
    }

    #[test]
    fn progress_moves_and_finishes() {
        assert!(Progress::new(0).is_none());
        let p = Progress::new(3).unwrap();
        assert!(p.is_first());
        assert_eq!(p.prev(), p);
        assert_eq!(p.label(), "1 / 3");
        let p2 = p.next().unwrap();
        assert_eq!(p2.index, 1);
        assert_eq!(p2.prev(), p);
        let p3 = p2.next().unwrap();
        assert!(p3.is_last());
        assert_eq!(p3.label(), "3 / 3");
        assert_eq!(p3.next(), None);
    }

    #[test]
    fn auto_start_once() {
        assert!(should_auto_start(None, true));
        assert!(!should_auto_start(None, false));
        assert!(!should_auto_start(Some("1"), true));
        assert!(should_auto_start(Some("0"), true));
    }

    #[test]
    fn card_stays_inside_and_beside_target() {
        let win = (1280., 820.);
        let card = (360., 200.);
        let inside = |(x, y): (f32, f32)| x >= 0. && y >= 0. && x + card.0 <= win.0 && y + card.1 <= win.1;
        // Toolbar at the top: card below it.
        let toolbar = Rect { x: 300., y: 38., w: 400., h: 44. };
        let o = card_origin(Some(toolbar), card, win);
        assert_eq!(o, (300., toolbar.bottom() + GAP));
        // Settings button at the top-right edge: pulled back inside.
        let gear = Rect { x: 1240., y: 6., w: 28., h: 26. };
        let o = card_origin(Some(gear), card, win);
        assert!(inside(o));
        assert!(o.1 > gear.bottom());
        // Something at the bottom: card above it.
        let low = Rect { x: 100., y: 700., w: 200., h: 60. };
        let o = card_origin(Some(low), card, win);
        assert_eq!(o.1, low.y - GAP - card.1);
        // A tall sidebar section: card to its right.
        let tall = Rect { x: 0., y: 60., w: 230., h: 740. };
        let o = card_origin(Some(tall), card, win);
        assert_eq!(o.0, tall.right() + GAP);
        assert!(inside(o));
        // Main area covering most of the window: centred on it.
        let main = Rect { x: 230., y: 82., w: 1050., h: 738. };
        assert!(inside(card_origin(Some(main), card, win)));
        // No target: centred.
        assert_eq!(card_origin(None, card, win), ((1280. - 360.) / 2., (820. - 200.) / 2.));
        // A tiny window still keeps the card on screen at the margin.
        assert_eq!(card_origin(Some(toolbar), card, (300., 200.)), (MARGIN, MARGIN));
    }

    #[test]
    fn padded_rect_is_clipped() {
        let r = Rect { x: 2., y: 2., w: 10., h: 10. }.padded_within(6., (100., 100.));
        assert_eq!(r, Rect { x: 0., y: 0., w: 18., h: 18. });
        let r = Rect { x: 90., y: 90., w: 10., h: 10. }.padded_within(6., (100., 100.));
        assert_eq!(r.right(), 100.);
        assert_eq!(r.bottom(), 100.);
    }
}
