//! Embedded terminal: `alacritty_terminal` runs the shell on a pty and keeps
//! the screen grid; this module paints the grid with gpui and feeds it keys.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use alacritty_terminal::event::{Event as TermEvent, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use alacritty_terminal::{Term, tty};
use futures_channel::mpsc::{UnboundedSender, unbounded};
use futures_util::StreamExt;
use gpui::{
    App, Bounds, ClipboardItem, Context, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, LayoutId, MouseButton, ParentElement, Pixels, Render,
    ScrollEvent, SharedString, Style, Styled, TextRun, UTF16Selection, Window, actions, div,
    fill, font, point, px, relative, rgb, size,
};

actions!(terminal, [TermUp, TermDown, TermPaste]);

/// Bindings in the `Terminal` context win over app bindings (↑/↓ move commits elsewhere).
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    let c = Some("Terminal");
    vec![
        KeyBinding::new("up", TermUp, c),
        KeyBinding::new("down", TermDown, c),
        KeyBinding::new(sec!("v"), TermPaste, c),
    ]
}

const FONT_SIZE: f32 = 12.5;
const LINE_H: f32 = 17.0;
const SCROLLBACK: usize = 5000;

// 솔 theme, dark: ink ground with low-chroma forest colours.
pub const BG: u32 = 0x1b1e1a;
const FG: u32 = 0xd2d1ca;
const ANSI: [u32; 16] = [
    0x1b1e1a, 0xcd958b, 0x85b18e, 0xb9a272, 0x80aace, 0xc593af, 0x6eb3b2, 0xc9c8c1, //
    0x6e6e68, 0xe2b0a7, 0xa3c9aa, 0xd0bb92, 0x9ec3e2, 0xdbafc7, 0x90caca, 0xfbfbf8,
];

#[derive(Clone)]
struct Listener(UnboundedSender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

struct TermSize {
    cols: usize,
    lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Terminal {
    term: Arc<FairMutex<Term<Listener>>>,
    notifier: Notifier,
    focus: FocusHandle,
    pub title: SharedString,
    pub exited: bool,
    cols: usize,
    lines: usize,
    /// IME composition shown at the cursor (e.g. Korean jamo being assembled).
    marked: Option<String>,
    scroll_accum: f32,
    last_bounds: Option<Bounds<Pixels>>,
    cell_w: Pixels,
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

/// A started shell: pty + parser thread, not yet attached to a view.
pub struct Session {
    term: Arc<FairMutex<Term<Listener>>>,
    notifier: Notifier,
    events: futures_channel::mpsc::UnboundedReceiver<TermEvent>,
    cols: usize,
    lines: usize,
}

impl Session {
    /// Spawn the user's login shell in `workdir`.
    pub fn start(workdir: PathBuf) -> anyhow::Result<Self> {
        let (tx, rx) = unbounded();
        let (cols, lines) = (80, 24);
        let term = Term::new(
            Config { scrolling_history: SCROLLBACK, ..Config::default() },
            &TermSize { cols, lines },
            Listener(tx.clone()),
        );
        let term = Arc::new(FairMutex::new(term));

        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "gitnamoo".to_string());
        if std::env::var_os("LANG").is_none() {
            env.insert("LANG".to_string(), "ko_KR.UTF-8".to_string());
        }
        let options = tty::Options { working_directory: Some(workdir), env, ..Default::default() };
        let window_size = WindowSize { num_lines: lines as u16, num_cols: cols as u16, cell_width: 8, cell_height: 17 };
        let pty = tty::new(&options, window_size, 0)?;
        let event_loop = EventLoop::new(term.clone(), Listener(tx), pty, false, false)?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();
        Ok(Self { term, notifier, events: rx, cols, lines })
    }
}

impl Terminal {
    pub fn new(session: Session, cx: &mut Context<Self>) -> Self {
        let Session { term, notifier, events: mut rx, cols, lines } = session;
        // Terminal events arrive on the pty thread; handle them on the UI thread.
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                let alive = this.update(cx, |t, cx| t.on_event(event, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            term,
            notifier,
            focus: cx.focus_handle(),
            title: "".into(),
            exited: false,
            cols,
            lines,
            marked: None,
            scroll_accum: 0.0,
            last_bounds: None,
            cell_w: px(7.5),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    fn on_event(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        match event {
            TermEvent::Wakeup => cx.notify(),
            TermEvent::Title(t) => {
                self.title = t.into();
                cx.notify();
            }
            TermEvent::ResetTitle => {
                self.title = "".into();
                cx.notify();
            }
            TermEvent::PtyWrite(s) => self.write(s.into_bytes()),
            TermEvent::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            TermEvent::ChildExit(_) | TermEvent::Exit => {
                self.exited = true;
                cx.notify();
            }
            _ => {}
        }
    }

    fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        if !self.exited {
            self.notifier.notify(bytes);
        }
    }

    /// Typing jumps back to the live screen if scrolled into history.
    fn input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(bytes);
        cx.notify();
    }

    fn app_cursor(&self) -> bool {
        self.term.lock().mode().contains(TermMode::APP_CURSOR)
    }

    fn arrow(&self, c: char) -> Vec<u8> {
        if self.app_cursor() { format!("\x1bO{c}") } else { format!("\x1b[{c}") }.into_bytes()
    }

    fn term_up(&mut self, _: &TermUp, _: &mut Window, cx: &mut Context<Self>) {
        let b = self.arrow('A');
        self.input(b, cx);
    }

    fn term_down(&mut self, _: &TermDown, _: &mut Window, cx: &mut Context<Self>) {
        let b = self.arrow('B');
        self.input(b, cx);
    }

    fn term_paste(&mut self, _: &TermPaste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let bytes = if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text };
        self.input(bytes.into_bytes(), cx);
    }

    /// Keys that are not text: control characters, navigation, editing.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return; // let the IME finish composing
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        if m.platform {
            return; // app shortcuts
        }
        let bytes: Option<Vec<u8>> = if m.control && ks.key.len() == 1 {
            let c = ks.key.as_bytes()[0].to_ascii_lowercase();
            match c {
                b'a'..=b'z' => Some(vec![c - b'a' + 1]),
                b'[' => Some(vec![0x1b]),
                b'\\' => Some(vec![0x1c]),
                b']' => Some(vec![0x1d]),
                _ => None,
            }
        } else {
            match ks.key.as_str() {
                "enter" => Some(b"\r".to_vec()),
                "backspace" => Some(if m.alt { b"\x1b\x7f".to_vec() } else { b"\x7f".to_vec() }),
                "tab" => Some(if m.shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() }),
                "escape" => Some(b"\x1b".to_vec()),
                "left" => Some(if m.alt { b"\x1bb".to_vec() } else { self.arrow('D') }),
                "right" => Some(if m.alt { b"\x1bf".to_vec() } else { self.arrow('C') }),
                "home" => Some(b"\x1b[H".to_vec()),
                "end" => Some(b"\x1b[F".to_vec()),
                "pageup" if m.shift => {
                    self.term.lock().scroll_display(Scroll::PageUp);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "pagedown" if m.shift => {
                    self.term.lock().scroll_display(Scroll::PageDown);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                "pageup" => Some(b"\x1b[5~".to_vec()),
                "pagedown" => Some(b"\x1b[6~".to_vec()),
                "delete" => Some(b"\x1b[3~".to_vec()),
                _ => None,
            }
        };
        if let Some(b) = bytes {
            self.input(b, cx);
            cx.stop_propagation();
        }
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = f32::from(ev.delta.pixel_delta(px(LINE_H)).y);
        self.scroll_accum += dy / LINE_H;
        let lines = self.scroll_accum.trunc() as i32;
        if lines != 0 {
            self.scroll_accum -= lines as f32;
            self.term.lock().scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    fn resize(&mut self, cols: usize, lines: usize, cell_w: Pixels) {
        if cols == self.cols && lines == self.lines || cols < 2 || lines < 1 {
            return;
        }
        self.cols = cols;
        self.lines = lines;
        self.term.lock().resize(TermSize { cols, lines });
        self.notifier.on_resize(WindowSize {
            num_lines: lines as u16,
            num_cols: cols as u16,
            cell_width: f32::from(cell_w) as u16,
            cell_height: LINE_H as u16,
        });
    }
}

// --------------------------------------------------------------------- colours

fn hex(c: u32) -> Hsla {
    rgb(c).into()
}

fn xterm_256(i: u8) -> Hsla {
    match i {
        0..=15 => hex(ANSI[i as usize]),
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            hex(step(i / 36) << 16 | step((i / 6) % 6) << 8 | step(i % 6))
        }
        _ => {
            let v = 8 + (i as u32 - 232) * 10;
            hex(v << 16 | v << 8 | v)
        }
    }
}

fn resolve(color: Color, colors: &alacritty_terminal::term::color::Colors, fg: bool) -> Hsla {
    let from_theme = |i: usize| colors[i].map(|c| hex((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32));
    match color {
        Color::Spec(c) => hex((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32),
        Color::Indexed(i) => from_theme(i as usize).unwrap_or_else(|| xterm_256(i)),
        Color::Named(n) => from_theme(n as usize).unwrap_or_else(|| {
            let i = n as usize;
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => hex(FG),
                NamedColor::DimForeground => hex(FG).opacity(0.7),
                NamedColor::Background => hex(BG),
                NamedColor::Cursor => hex(FG),
                _ if i < 16 => hex(ANSI[i]),
                // Dim variants (DimBlack..DimWhite) follow Cursor.
                _ if (NamedColor::DimBlack as usize..NamedColor::DimBlack as usize + 8).contains(&i) => {
                    hex(ANSI[i - NamedColor::DimBlack as usize]).opacity(0.7)
                }
                _ => hex(if fg { FG } else { BG }),
            }
        }),
    }
}

// ------------------------------------------------------------------- element

struct Segment {
    col: usize,
    text: String,
    fg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
}

struct Frame {
    rows: Vec<(Vec<(usize, usize, Hsla)>, Vec<Segment>)>,
    cursor: Option<(usize, usize, bool)>,
    cell_w: Pixels,
}

struct TerminalElement {
    view: Entity<Terminal>,
    focused: bool,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let mono = font(crate::theme::MONO);
        let probe = TextRun { len: 1, font: mono.clone(), color: hex(FG), background_color: None, underline: None, strikethrough: None };
        let cell_w = window.text_system().shape_line("M".into(), px(FONT_SIZE), &[probe], None).width;
        let cols = (f32::from(bounds.size.width - px(12.)) / f32::from(cell_w)).floor().max(2.0) as usize;
        let lines = (f32::from(bounds.size.height - px(8.)) / LINE_H).floor().max(1.0) as usize;
        self.view.update(cx, |t, _| {
            t.resize(cols, lines, cell_w);
            t.last_bounds = Some(bounds);
            t.cell_w = cell_w;
        });

        let view = self.view.read(cx);
        let term = view.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let mut rows: Vec<(Vec<(usize, usize, Hsla)>, Vec<Segment>)> = (0..lines).map(|_| (Vec::new(), Vec::new())).collect();
        let default_bg = hex(BG);
        for cell in content.display_iter {
            let row = cell.point.line.0 + offset;
            if row < 0 || row as usize >= lines {
                continue;
            }
            let (bgs, segs) = &mut rows[row as usize];
            let col = cell.point.column.0;
            let flags = cell.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) || flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (resolve(cell.fg, content.colors, true), resolve(cell.bg, content.colors, false));
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = fg.opacity(0.7);
            }
            let width = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            if bg != default_bg {
                match bgs.last_mut() {
                    Some((s, n, c)) if *c == bg && *s + *n == col => *n += width,
                    _ => bgs.push((col, width, bg)),
                }
            }
            let ch = if flags.contains(Flags::HIDDEN) { ' ' } else { cell.c };
            if ch == ' ' && !flags.intersects(Flags::ALL_UNDERLINES) {
                continue;
            }
            let (bold, italic, underline) =
                (flags.contains(Flags::BOLD), flags.contains(Flags::ITALIC), flags.intersects(Flags::ALL_UNDERLINES));
            // Narrow cells with the same style join one segment; wide glyphs stand
            // alone so every segment starts exactly on its cell column.
            match segs.last_mut() {
                Some(s)
                    if width == 1
                        && s.fg == fg
                        && s.bold == bold
                        && s.italic == italic
                        && s.underline == underline
                        && s.col + s.text.chars().count() == col
                        && s.text.is_ascii()
                        && ch.is_ascii() =>
                {
                    s.text.push(ch)
                }
                _ => segs.push(Segment { col, text: ch.to_string(), fg, bold, italic, underline }),
            }
        }
        let c = content.cursor.point;
        let cursor_row = c.line.0 + offset;
        let cursor = (content.mode.contains(TermMode::SHOW_CURSOR) && cursor_row >= 0 && (cursor_row as usize) < lines)
            .then(|| (cursor_row as usize, c.column.0, self.focused));
        Frame { rows, cursor, cell_w }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.view.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.view.clone()), cx);
        window.paint_quad(fill(bounds, hex(BG)));
        let origin = bounds.origin + point(px(6.), px(4.));
        let cw = frame.cell_w;
        let at = |row: usize, col: usize| origin + point(cw * col as f32, px(LINE_H * row as f32));
        let mono = font(crate::theme::MONO);

        for (row, (bgs, _)) in frame.rows.iter().enumerate() {
            for &(col, n, color) in bgs {
                window.paint_quad(fill(Bounds::new(at(row, col), size(cw * n as f32, px(LINE_H))), color));
            }
        }
        if let Some((row, col, focused)) = frame.cursor {
            let b = Bounds::new(at(row, col), size(cw, px(LINE_H)));
            if focused {
                window.paint_quad(fill(b, hex(0xa09f98)));
            } else {
                window.paint_quad(gpui::outline(b, hex(0xa09f98), gpui::BorderStyle::Solid));
            }
        }
        for (row, (_, segs)) in frame.rows.iter().enumerate() {
            for s in segs {
                let mut f = mono.clone();
                if s.bold {
                    f.weight = gpui::FontWeight::BOLD;
                }
                if s.italic {
                    f.style = gpui::FontStyle::Italic;
                }
                let run = TextRun {
                    len: s.text.len(),
                    font: f,
                    color: s.fg,
                    background_color: None,
                    underline: s.underline.then(|| gpui::UnderlineStyle { color: Some(s.fg), thickness: px(1.), wavy: false }),
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(s.text.clone().into(), px(FONT_SIZE), &[run], None);
                line.paint(at(row, s.col), px(LINE_H), gpui::TextAlign::Left, None, window, cx).ok();
            }
        }
        // IME composition at the cursor.
        let marked = self.view.read(cx).marked.clone();
        if let (Some(text), Some((row, col, _))) = (marked, frame.cursor) {
            let run = TextRun {
                len: text.len(),
                font: mono,
                color: hex(0xfbfbf8),
                background_color: Some(hex(0x383c37)),
                underline: Some(gpui::UnderlineStyle { color: Some(hex(0xfbfbf8)), thickness: px(1.), wavy: false }),
                strikethrough: None,
            };
            let line = window.text_system().shape_line(text.into(), px(FONT_SIZE), &[run], None);
            line.paint(at(row, col), px(LINE_H), gpui::TextAlign::Left, None, window, cx).ok();
        }
    }
}

impl EntityInputHandler for Terminal {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        Some(self.marked.clone().unwrap_or_default())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let n = self.marked.as_ref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection { range: n..n, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        if !text.is_empty() {
            self.input(text.as_bytes().to_vec(), cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // Place the IME candidate window at the cursor cell.
        let term = self.term.lock();
        let c = term.renderable_content().cursor.point;
        let row = (c.line.0 + term.grid().display_offset() as i32).max(0) as f32;
        let origin = bounds.origin + point(px(6.) + self.cell_w * c.column.0 as f32, px(4. + LINE_H * row));
        Some(Bounds::new(origin, size(self.cell_w, px(LINE_H))))
    }

    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        div()
            .key_context("Terminal")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::term_up))
            .on_action(cx.listener(Self::term_down))
            .on_action(cx.listener(Self::term_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .bg(hex(BG))
            .overflow_hidden()
            .child(TerminalElement { view: cx.entity(), focused })
            .when(self.exited, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .right_3()
                        .px_2()
                        .rounded_sm()
                        .bg(hex(0x383c37))
                        .text_xs()
                        .text_color(hex(FG))
                        .child("프로세스가 종료되었습니다"),
                )
            })
    }
}

use gpui::prelude::FluentBuilder;

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use alacritty_terminal::event::Notify;
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point};

    use super::Session;

    fn screen_text(s: &Session) -> String {
        let term = s.term.lock();
        let grid = term.grid();
        let mut out = String::new();
        for line in 0..grid.screen_lines() as i32 {
            for col in 0..grid.columns() {
                out.push(grid[Point::new(Line(line), Column(col))].c);
            }
            out.push('\n');
        }
        out
    }

    /// Screen text with soft-wrapped rows joined (long paths wrap at 80 columns).
    fn unwrapped(text: &str) -> String {
        text.lines().map(str::trim_end).collect::<Vec<_>>().join("")
    }

    /// The shell starts in the repository folder and runs commands.
    #[test]
    fn shell_runs_in_workdir() {
        let dir = std::env::temp_dir().join(format!("gitnamoo-term-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let s = Session::start(dir.clone()).expect("pty");
        // Wait for the prompt (it shows the folder name) before typing.
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();
        let ready = Instant::now() + Duration::from_secs(10);
        while Instant::now() < ready && !screen_text(&s).contains(&name) {
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_millis(300));
        s.notifier.notify(b"echo GITNAMOO_$((40+2)); pwd\r".to_vec());
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut text = String::new();
        while Instant::now() < deadline {
            text = screen_text(&s);
            if text.contains("GITNAMOO_42") && unwrapped(&text).contains(dir.to_str().unwrap()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = s.notifier.0.send(alacritty_terminal::event_loop::Msg::Shutdown);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains("GITNAMOO_42"), "command output expected:\n{text}");
        assert!(unwrapped(&text).contains(dir.to_str().unwrap()), "pwd should be the workdir:\n{text}");
    }
}
