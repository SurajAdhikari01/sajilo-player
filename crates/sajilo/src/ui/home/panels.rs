//! Home's paired panels: Up next and Coming up, and the cards of
//! upcoming shows.

use super::{
    ACCENT, Action, CARD_RADIUS, Color32, FontId, Icon, Rect, Sense, TitleView, Ui, UpcomingView,
    auto_fill, column_left, content_width, continue_episode, continue_time, egui, episode_code,
    fade, fit, hide_from_continue, icons, indented, paint_two_tone, per_show, pos2,
    resume_fraction, theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// The rest of Continue watching as a soft panel of rows, up to six.
/// Up next, then what airs soon. When both are short they share a row:
/// one still and one card each on a line of their own looked empty.
pub(super) fn up_next_and_coming(
    ui: &mut Ui,
    going: &[&TitleView],
    upcoming: &[UpcomingView],
    titles: &[TitleView],
    actions: &mut Vec<Action>,
) {
    let going = &going[..going.len().min(6)];
    let shows = per_show(upcoming);
    let width = content_width(ui);
    let side_by_side =
        width >= 1000.0 && (1..=3).contains(&going.len()) && (1..=3).contains(&shows.len());
    if side_by_side {
        indented(ui, |ui| paired(ui, going, &shows, titles, width, actions));
        ui.add_space(40.0);
        return;
    }
    if !going.is_empty() {
        indented(ui, |ui| up_next_panel(ui, going, width, actions));
        ui.add_space(40.0);
    }
    if !shows.is_empty() {
        indented(ui, |ui| coming_up_body(ui, &shows, titles, width, actions));
        ui.add_space(40.0);
    }
}

/// Padding inside the Up next and Coming up panels.
pub(super) const PANEL_PAD: f32 = 32.0;
/// A panel's two-tone heading (two lines of 22) and the gap under it.
pub(super) const PANEL_HEAD: f32 = 22.0 * 1.15 * 2.0 + 26.0;
/// Space between columns of rows inside a panel.
pub(super) const PANEL_COL_GAP: f32 = 48.0;

/// Height of a panel holding `rows` rows of Up next's size.
pub(super) fn panel_height(rows: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a few rows")]
    let rows_h = (rows.max(1) as f32).mul_add(UP_THUMB.y + UP_GAP, -UP_GAP);
    PANEL_PAD.mul_add(2.0, PANEL_HEAD) + rows_h
}

/// Up next and Coming up as two matching panels on one line: same height,
/// same heading, same row grid, so a row on the left faces one on the right.
pub(super) fn paired(
    ui: &mut Ui,
    going: &[&TitleView],
    shows: &[(&UpcomingView, usize)],
    titles: &[TitleView],
    width: f32,
    actions: &mut Vec<Action>,
) {
    let gap = 24.0;
    let half = (width - gap) / 2.0;
    let inner_w = PANEL_PAD.mul_add(-2.0, half);
    let (left_cols, left_w) = auto_fill(inner_w, 360.0, PANEL_COL_GAP, 3);
    let (right_cols, right_w) = auto_fill(inner_w, 360.0, PANEL_COL_GAP, 3);
    let rows = going
        .len()
        .div_ceil(left_cols)
        .max(shows.len().div_ceil(right_cols));
    let (rect, _) = ui.allocate_exact_size(vec2(width, panel_height(rows)), Sense::hover());
    let left = Rect::from_min_size(rect.min, vec2(half, rect.height()));
    let right = Rect::from_min_max(pos2(rect.right() - half, rect.top()), rect.max);
    up_next_into(ui, going, left, (left_cols, left_w), actions);

    ui.painter()
        .rect_filled(right, CARD_RADIUS, theme::surface());
    let inner = right.shrink(PANEL_PAD);
    let ink = (theme::text(), theme::muted());
    let head = paint_two_tone(
        ui,
        inner.min,
        (t("Coming up"), "on your shows"),
        22.0,
        ink,
        inner.width() - 150.0,
    );
    calendar_link(ui, pos2(inner.right(), inner.top() + head), actions);
    let top = inner.top() + PANEL_HEAD;
    for (i, (episode, more)) in shows.iter().enumerate() {
        let (col, row) = (i % right_cols, i / right_cols);
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let y = (row as f32).mul_add(UP_THUMB.y + UP_GAP, top);
        let cell = Rect::from_min_size(
            pos2(column_left(inner.left(), col, right_w, PANEL_COL_GAP), y),
            vec2(right_w, UP_THUMB.y),
        );
        if coming_row(ui, episode, *more, show_progress(titles, episode), cell).clicked() {
            actions.push(Action::OpenEpisode {
                title: episode.title_id.clone(),
                key: episode.key.clone(),
            });
        }
    }
}

/// How much of a show's episodes you've watched, 0 to 1.
pub(super) fn show_progress(titles: &[TitleView], episode: &UpcomingView) -> f32 {
    titles
        .iter()
        .find(|t| t.id == episode.title_id)
        .filter(|t| t.total > 0)
        .map_or(0.0, |t| {
            #[expect(clippy::cast_precision_loss, reason = "episode counts")]
            let f = t.watched as f32 / t.total as f32;
            f
        })
}

/// "Full calendar →", its right end and baseline at `anchor`.
pub(super) fn calendar_link(ui: &Ui, anchor: egui::Pos2, actions: &mut Vec<Action>) {
    let Some(link) = fit(
        ui,
        t("Full calendar →"),
        FontId::new(14.0, theme::semibold()),
        theme::text(),
        200.0,
    ) else {
        return;
    };
    let at = Rect::from_min_size(
        pos2(anchor.x - link.size().x, anchor.y - link.size().y - 2.0),
        link.size(),
    );
    let response = ui
        .interact(
            at.expand(6.0),
            ui.scope_id().with("full-calendar"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let tint = if response.hovered() {
        ACCENT
    } else {
        theme::text()
    };
    ui.painter().galley(at.min, link, tint);
    if response.clicked() {
        actions.push(Action::Go(super::super::Screen::Calendar));
    }
}

/// One show in the paired Coming up panel, shaped like an Up next row:
/// poster, the show with a status chip, how far you are, the episode and when.
pub(super) fn coming_row(
    ui: &Ui,
    episode: &UpcomingView,
    more: usize,
    progress: f32,
    cell: Rect,
) -> egui::Response {
    let response = ui
        .interact(
            cell,
            ui.scope_id().with(("coming-row", &episode.title_id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = super::super::access::button(response, &episode.title);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if hover > 0.0 {
        ui.painter().rect_filled(
            cell.expand(10.0),
            UP_RADIUS + 10,
            theme::wash(fade(12.0, hover)),
        );
    }
    let poster = Rect::from_min_size(cell.min, vec2(UP_THUMB.y * 2.0 / 3.0, UP_THUMB.y));
    theme::cover_or_colors(
        ui,
        episode.poster_url.as_deref(),
        poster,
        2.0 / 3.0,
        UP_RADIUS,
        theme::title_colors(&episode.title),
    );
    let left = poster.right() + 18.0;
    let text_w = (cell.right() - left).max(40.0);
    let chip_w = status_chip(ui, episode, pos2(cell.right(), cell.top() + 4.0), true).width();
    if let Some(name) = fit(
        ui,
        &episode.title,
        FontId::new(17.0, theme::semibold()),
        theme::text(),
        text_w - chip_w - 12.0,
    ) {
        ui.painter()
            .galley(pos2(left, cell.top() + 6.0), name, theme::text());
    }
    let line = Rect::from_min_size(pos2(left, cell.top() + 34.0), vec2(text_w, 14.0));
    theme::dot_line(ui, line, progress, theme::text());
    let painter = ui.painter();
    let y = cell.top() + 54.0;
    painter.text(
        pos2(left, y),
        egui::Align2::LEFT_TOP,
        crate::ui::icons::icon(crate::ui::icons::Icon::Play),
        FontId::proportional(13.0),
        ACCENT,
    );
    let more_w = if more > 0 {
        painter
            .text(
                pos2(cell.right(), y),
                egui::Align2::RIGHT_TOP,
                tf(format!("+{more} more")),
                FontId::proportional(13.0),
                theme::muted(),
            )
            .width()
            + 12.0
    } else {
        0.0
    };
    let mut detail = episode_code(&episode.label);
    if let Some(name) = &episode.name {
        detail = format!("{detail} · {name}");
    }
    if !episode.aired {
        let when = episode
            .time
            .as_ref()
            .map_or_else(|| episode.when.clone(), |t| format!("{} {t}", episode.when));
        detail = format!("{detail} · {when}");
    }
    if let Some(g) = fit(
        ui,
        &detail,
        FontId::proportional(13.0),
        theme::muted(),
        text_w - 12.0 - more_w,
    ) {
        ui.painter().galley(pos2(left + 12.0, y), g, theme::muted());
    }
    response
}

/// A small rounded status with its top at `at.y`, starting at `at.x` or
/// ending there when `from_right`; tinted red for news; a check mark once it's on
/// this computer. Returns where it went.
pub(super) fn status_chip(
    ui: &Ui,
    episode: &UpcomingView,
    at: egui::Pos2,
    from_right: bool,
) -> Rect {
    let painter = ui.painter();
    // On this computer: just the saved mark, no words.
    if episode.aired && episode.have {
        let galley = painter.layout_no_wrap(
            icons::icon(Icon::CircleCheck),
            FontId::proportional(17.0),
            theme::good(),
        );
        let size = galley.size();
        let x = if from_right { at.x - size.x } else { at.x };
        let mark = Rect::from_min_size(pos2(x, at.y + 2.0), size);
        painter.galley(mark.min, galley, theme::good());
        ui.interact(
            mark.expand(4.0),
            ui.scope_id().with(("saved", &episode.title_id)),
            Sense::hover(),
        )
        .on_hover_text(t("Downloaded, ready to watch"));
        return mark;
    }
    let (text, color) = badge(episode);
    let galley = painter.layout_no_wrap(text, FontId::new(11.5, theme::semibold()), color);
    let size = galley.size() + vec2(16.0, 8.0);
    let x = if from_right { at.x - size.x } else { at.x };
    let chip = Rect::from_min_size(pos2(x, at.y), size);
    painter.rect_filled(chip, 6, color.gamma_multiply(0.14));
    painter.galley(
        pos2(chip.left() + 8.0, chip.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    chip
}

/// A show card's status and its colour.
pub(super) fn badge(episode: &UpcomingView) -> (String, Color32) {
    let (text, red) = badge_for(episode);
    let color = if red {
        ACCENT
    } else if episode.aired {
        theme::good()
    } else {
        theme::text_soft()
    };
    (text, color)
}

pub(super) fn up_next_panel(
    ui: &mut Ui,
    titles: &[&TitleView],
    width: f32,
    actions: &mut Vec<Action>,
) {
    let grid = auto_fill(PANEL_PAD.mul_add(-2.0, width), 360.0, PANEL_COL_GAP, 3);
    let rows = titles.len().div_ceil(grid.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, panel_height(rows)), Sense::hover());
    up_next_into(ui, titles, rect, grid, actions);
}

/// The Up next panel in `rect`, its rows `columns` across of `col_w` each.
pub(super) fn up_next_into(
    ui: &Ui,
    titles: &[&TitleView],
    rect: Rect,
    (columns, col_w): (usize, f32),
    actions: &mut Vec<Action>,
) {
    theme::rose_panel(ui, rect, 4);
    let inner = rect.shrink(PANEL_PAD);
    let ink = (theme::text(), theme::muted());
    paint_two_tone(ui, inner.min, ("Up", "next"), 22.0, ink, inner.width());
    let top = inner.top() + PANEL_HEAD;
    for (i, title) in titles.iter().enumerate() {
        let (col, row) = (i % columns, i / columns);
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let y = (row as f32).mul_add(UP_THUMB.y + UP_GAP, top);
        let cell = Rect::from_min_size(
            pos2(column_left(inner.left(), col, col_w, PANEL_COL_GAP), y),
            vec2(col_w, UP_THUMB.y),
        );
        up_next_row(ui, title, cell, actions);
    }
}

/// An Up next still: 16:9, big enough to tell the episode by.
pub(super) const UP_THUMB: egui::Vec2 = vec2(144.0, 81.0);
/// Space between Up next rows.
pub(super) const UP_GAP: f32 = 32.0;
/// Corners of an Up next still; its hover backdrop's follow them.
pub(super) const UP_RADIUS: u8 = 6;

/// One row of Up next: a still, the show, a progress line, what's next.
pub(super) fn up_next_row(ui: &Ui, title: &TitleView, cell: Rect, actions: &mut Vec<Action>) {
    let Some(next) = &title.up_next else {
        return;
    };
    let response = ui
        .interact(
            cell,
            ui.scope_id().with(("up-next", &title.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = super::super::access::button(response, &title.name);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), theme::HOVER_SECS);
    if hover > 0.0 {
        ui.painter().rect_filled(
            cell.expand(10.0),
            UP_RADIUS + 10,
            theme::wash(fade(12.0, hover)),
        );
    }
    let thumb = Rect::from_min_size(cell.min, UP_THUMB);
    let (top, bottom) = theme::title_colors(&title.name);
    theme::cover_or_colors(
        ui,
        next.still_url
            .as_ref()
            .or(title.backdrop_url.as_ref())
            .map(String::as_str),
        thumb,
        16.0 / 9.0,
        UP_RADIUS,
        (top, bottom),
    );
    let left = thumb.right() + 18.0;
    let text_w = (cell.right() - left).max(40.0);
    if let Some(name) = fit(
        ui,
        &title.name,
        FontId::new(17.0, theme::semibold()),
        theme::text(),
        text_w,
    ) {
        ui.painter()
            .galley(pos2(left, cell.top() + 6.0), name, theme::text());
    }
    let line = Rect::from_min_size(pos2(left, cell.top() + 34.0), vec2(text_w, 14.0));
    let fraction = if next.resume {
        resume_fraction(next)
    } else {
        0.0
    };
    theme::dot_line(ui, line, fraction, theme::text());
    let mut detail = continue_episode(next);
    let time = continue_time(next);
    if !time.is_empty() {
        detail = if detail.is_empty() {
            time
        } else {
            format!("{detail} · {time}")
        };
    }
    let painter = ui.painter();
    let y = cell.top() + 54.0;
    painter.text(
        pos2(left, y),
        egui::Align2::LEFT_TOP,
        crate::ui::icons::icon(crate::ui::icons::Icon::Play),
        FontId::proportional(13.0),
        ACCENT,
    );
    if let Some(g) = fit(
        ui,
        &detail,
        FontId::proportional(13.0),
        theme::muted(),
        text_w - 12.0,
    ) {
        ui.painter().galley(pos2(left + 12.0, y), g, theme::muted());
    }
    response.context_menu(|ui| {
        if ui
            .button(icons::with_label(
                Icon::EyeOff,
                t("Remove from Continue watching"),
            ))
            .clicked()
        {
            actions.push(hide_from_continue(title));
            ui.close();
        }
        if ui
            .button(icons::with_label(Icon::Info, t("Go to show")))
            .clicked()
        {
            actions.push(Action::OpenLibraryTitle(title.id.clone()));
            ui.close();
        }
    });
    if response.clicked() {
        actions.push(Action::ResumeTitle(title.id.clone()));
    }
}

/// Coming up on your shows: one card per show, never one per episode.
pub(super) fn coming_up_body(
    ui: &mut Ui,
    shows: &[(&UpcomingView, usize)],
    titles: &[TitleView],
    width: f32,
    actions: &mut Vec<Action>,
) {
    let (columns, card_w) = auto_fill(width, 340.0, 16.0, 4);
    let shows = &shows[..shows.len().min(columns * 2)];
    {
        let (head, _) = ui.allocate_exact_size(vec2(width, 22.0 * 1.15 * 2.0), Sense::hover());
        paint_two_tone(
            ui,
            head.min,
            (t("Coming up"), "on your shows"),
            22.0,
            (theme::text(), theme::muted()),
            width - 160.0,
        );
        calendar_link(ui, pos2(head.right(), head.bottom()), actions);
        ui.add_space(20.0);
        let rows = shows.len().div_ceil(columns);
        #[expect(clippy::cast_precision_loss, reason = "a few rows")]
        let (rect, _) = ui.allocate_exact_size(
            vec2(width, (rows as f32).mul_add(SHOW_CARD_H + 16.0, -16.0)),
            Sense::hover(),
        );
        for (i, (episode, more)) in shows.iter().enumerate() {
            let (col, row) = (i % columns, i / columns);
            #[expect(clippy::cast_precision_loss, reason = "a few rows")]
            let y = (row as f32).mul_add(SHOW_CARD_H + 16.0, rect.top());
            let card = Rect::from_min_size(
                pos2(column_left(rect.left(), col, card_w, 16.0), y),
                vec2(card_w, SHOW_CARD_H),
            );
            if show_card(ui, episode, *more, show_progress(titles, episode), card).clicked() {
                actions.push(Action::OpenEpisode {
                    title: episode.title_id.clone(),
                    key: episode.key.clone(),
                });
            }
        }
    }
}

pub(super) const SHOW_CARD_H: f32 = 20.0 + 104.0 + 16.0 + 14.0 + 4.0 + 16.0 + 20.0;

/// One show's card: poster, a badge, the show over its next episode, then
/// how far you are and when it airs.
pub(super) fn show_card(
    ui: &Ui,
    episode: &UpcomingView,
    more: usize,
    progress: f32,
    rect: Rect,
) -> egui::Response {
    let response = ui
        .interact(
            rect,
            ui.scope_id().with(("coming-up", &episode.title_id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::button(response, &episode.title);
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered(),
        theme::HOVER_SECS,
    );
    ui.painter().rect_filled(
        rect,
        CARD_RADIUS,
        theme::surface().lerp_to_gamma(theme::surface_hover(), hover),
    );
    let inner = rect.shrink(20.0);
    let poster = Rect::from_min_size(inner.min, vec2(72.0, 104.0));
    let (top, bottom) = theme::title_colors(&episode.title);
    theme::cover_or_colors(
        ui,
        episode.poster_url.as_deref(),
        poster,
        2.0 / 3.0,
        CARD_RADIUS,
        (top, bottom),
    );
    let left = poster.right() + 16.0;
    let text_w = (inner.right() - left).max(40.0);
    let chip = status_chip(ui, episode, pos2(left, inner.top()), false);
    let y = chip.bottom() + 8.0;
    if let Some(name) = fit(
        ui,
        &episode.title,
        FontId::new(17.0, theme::bold()),
        theme::text(),
        text_w,
    ) {
        ui.painter().galley(pos2(left, y), name, theme::text());
    }
    let mut line = episode_code(&episode.label);
    if let Some(name) = &episode.name {
        line = format!("{line}  {name}");
    }
    if let Some(g) = fit(
        ui,
        &line,
        FontId::new(14.0, theme::semibold()),
        theme::muted(),
        text_w,
    ) {
        ui.painter().galley(pos2(left, y + 21.0), g, theme::muted());
    }
    let line_rect = Rect::from_min_size(
        pos2(inner.left(), poster.bottom() + 16.0),
        vec2(inner.width(), 14.0),
    );
    theme::dot_line(ui, line_rect, progress, theme::text());
    let when = episode
        .time
        .as_ref()
        .map_or_else(|| episode.when.clone(), |t| format!("{} {t}", episode.when));
    let foot_y = line_rect.bottom() + 4.0;
    let painter = ui.painter();
    painter.text(
        pos2(inner.left(), foot_y),
        egui::Align2::LEFT_TOP,
        crate::ui::icons::icon(crate::ui::icons::Icon::Play),
        FontId::proportional(12.5),
        ACCENT,
    );
    painter.text(
        pos2(inner.left() + 12.0, foot_y),
        egui::Align2::LEFT_TOP,
        if episode.have {
            tf(format!("{when} · ready"))
        } else {
            when
        },
        FontId::proportional(12.5),
        theme::muted(),
    );
    if more > 0 {
        painter.text(
            pos2(inner.right(), foot_y),
            egui::Align2::RIGHT_TOP,
            tf(format!("then {more} more")),
            FontId::proportional(12.5),
            theme::muted(),
        );
    }
    response
}

/// The badge on a show's card, and whether it's the red kind.
pub(super) fn badge_for(episode: &UpcomingView) -> (String, bool) {
    if episode.aired && !episode.have {
        (t("Out now").to_owned(), true)
    } else if episode.aired {
        (t("Ready").to_owned(), false)
    } else if episode.label.ends_with("E01") && !episode.label.starts_with("S01") {
        (t("New season").to_owned(), true)
    } else if episode.when == "Today" {
        (t("Today").to_owned(), true)
    } else {
        (episode.when.clone(), false)
    }
}
