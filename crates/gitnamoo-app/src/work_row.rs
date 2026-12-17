//! 작업사항 as the first row of the commit list: always shown above the
//! commits, it opens the changes screen in place of the commit inspector,
//! and its ✕ closes it again.

use super::*;

/// Height of the 작업사항 panel when nothing was saved yet.
pub(super) const CHANGES_H: f32 = 460.0;

impl RepoView {
    /// Open 작업사항 under the commit list (⌘⇧C and the row).
    pub(super) fn open_changes(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Changes;
        self.changes_view.update(cx, |c, cx| c.refresh(cx));
        cx.notify();
    }

    /// ✕ on the panel: nothing shows under the commit list until a row is picked.
    pub(super) fn close_changes(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Commits;
        self.inspector_open = false;
        cx.notify();
    }

    /// The fixed top row, laid out like a commit row: a dashed node on the
    /// checked-out branch's lane (the commit not made yet) joined to HEAD below,
    /// and a "작업사항" button in the message column.
    pub(super) fn render_work_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.mode == Mode::Changes;
        let n = self.changes;
        let graph_w = self.graph_width();
        let lane = self.trunk.map_or(0, |(_, l)| l).min(graph_paint::MAX_DRAWN_LANES - 1);
        // HEAD is the first commit row: draw the line down to it.
        let joins_head = self.hx.search.is_none() && self.history.as_ref().is_some_and(|h| h.head_row == Some(0));
        let ring_color: gpui::Hsla = if n > 0 { theme::accent().into() } else { theme::text_muted().into() };
        let line_color: gpui::Hsla = theme::trunk();
        let row_bg: gpui::Hsla = if open { theme::selection().into() } else { theme::sidebar_bg().into() };
        let graph = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x = bounds.origin.x + px(10. + graph_paint::LANE_W * lane as f32 + graph_paint::LANE_W / 2.);
                let mid = bounds.origin.y + bounds.size.height / 2.;
                let bottom = bounds.origin.y + bounds.size.height;
                let r = px(6.5);
                if joins_head {
                    // A dotted stem: work in progress on top of HEAD.
                    let mut y = mid + r + px(2.);
                    while y < bottom {
                        let h = px(3.).min(bottom - y);
                        window.paint_quad(gpui::fill(gpui::Bounds { origin: gpui::point(x - px(1.25), y), size: gpui::size(px(2.5), h) }, line_color));
                        y += px(5.);
                    }
                }
                window.paint_quad(gpui::quad(
                    gpui::Bounds { origin: gpui::point(x - r, mid - r), size: gpui::size(r * 2., r * 2.) },
                    r,
                    row_bg,
                    px(2.),
                    ring_color,
                    gpui::BorderStyle::Dashed,
                ));
            },
        )
        .w(px(graph_w))
        .h_full()
        .flex_shrink_0();

        let badge = (n > 0).then(|| {
            div()
                .px(px(6.))
                .h(px(16.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(theme::accent())
                .text_color(theme::on_accent())
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(n.to_string())
        });
        // Looks like a button so it invites a click; the whole row reacts.
        let button = div()
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(22.))
            .pl_2()
            .pr_1p5()
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .shadow_sm()
            .when(open, |d| d.bg(theme::accent()).border_color(theme::accent()).text_color(theme::on_accent()))
            .when(!open, |d| d.bg(theme::bg()).border_color(theme::border()).text_color(theme::text()))
            .group_hover("work-row", |s| s.border_color(theme::accent()))
            .child(svg().path(icons::CHANGES).size(px(13.)).text_color(if open { theme::on_accent() } else { theme::accent() }))
            .child(div().font_weight(FontWeight::MEDIUM).child("작업사항"))
            .children(badge.filter(|_| !open))
            .when(open && n > 0, |d| d.child(div().text_xs().opacity(0.85).child(n.to_string())))
            .child(
                svg()
                    .path(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT })
                    .size(px(10.))
                    .text_color(if open { theme::on_accent() } else { theme::text_muted() }),
            );
        let hint = if n == 0 {
            "변경 없음".to_string()
        } else if open {
            "준비하고 커밋하세요".to_string()
        } else {
            format!("커밋하지 않은 변경 {n}개 · 눌러서 열기")
        };

        div()
            .id("work-row")
            .group("work-row")
            .relative()
            .w_full()
            .flex()
            .items_center()
            .h(px(ROW_H + 8.))
            .px_2()
            .gap_2()
            .flex_shrink_0()
            .text_sm()
            .border_b_1()
            .border_color(theme::border())
            .bg(row_bg)
            .cursor_pointer()
            .when(!open, |d| d.hover(|s| s.bg(theme::hover())))
            .child(graph)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(button)
                    .child(div().min_w_0().truncate().text_xs().text_color(theme::text_muted()).child(hint)),
            )
            // Same columns as a commit row (author, date, hash) so the table lines up.
            .child(div().w(px(self.cols.author)).flex_shrink_0())
            .child(div().w(px(self.cols.date)).flex_shrink_0())
            .child(div().w(px(self.cols.sha)).flex_shrink_0())
            .child(tour_view::anchor("nav"))
            .tooltip(|_, cx| {
                tooltip(if cfg!(target_os = "macos") { "작업사항 열기/닫기 (⌘⇧C)" } else { "작업사항 열기/닫기 (Ctrl+Shift+C)" }, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                if this.mode == Mode::Changes {
                    this.close_changes(cx);
                } else {
                    this.open_changes(cx);
                }
            }))
            .into_any_element()
    }

    /// `changes_full` ("크게 보기"): it takes the whole area and hides the commit list.
    pub(super) fn render_changes_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let full = self.changes_full;
        let resize = splitter(
            "changes-resize",
            false,
            true,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.drag = Some(Drag::Changes { start_y: f32::from(ev.position.y), start_h: this.changes_h });
                cx.stop_propagation();
            }),
        );
        let title = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(32.))
            .pl_3()
            .pr_1p5()
            .flex_shrink_0()
            .bg(theme::sidebar_bg())
            .border_b_1()
            .border_color(theme::border())
            .text_sm()
            .child(svg().path(icons::CHANGES).size(px(14.)).text_color(theme::text_muted()))
            .child(div().font_weight(FontWeight::MEDIUM).child("작업사항"))
            .child(div().flex_1())
            .child(
                div()
                    .id("changes-full")
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .when(full, |d| d.bg(theme::selection()))
                    .hover(|s| s.bg(theme::hover()))
                    .tooltip(move |_, cx| tooltip(if full { "작게 보기: 커밋 목록을 다시 보여 줍니다" } else { "크게 보기: 커밋 목록을 가리고 작업사항만 봅니다" }, cx))
                    .child(svg().path(if full { icons::COLLAPSE } else { icons::EXPAND }).size(px(13.)).text_color(theme::text_muted()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.changes_full = !this.changes_full;
                        this.save_layout();
                        cx.notify();
                    })),
            )
            .child(crate::modal::close_icon("changes-close", cx.listener(|this, _, _, cx| this.close_changes(cx))));
        div()
            .flex()
            .flex_col()
            .when(full, |d| d.flex_1().min_h_0())
            .when(!full, |d| {
                d.h(px(self.changes_h))
                    // Leave room for the commit list in a small window.
                    .max_h(gpui::relative(0.75))
                    .flex_shrink_0()
                    .child(resize)
            })
            .child(title)
            .child(div().flex_1().min_h_0().child(self.changes_view.clone()))
            .into_any_element()
    }
}
