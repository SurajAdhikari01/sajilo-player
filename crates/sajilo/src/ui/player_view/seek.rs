//! The seek bar, its preview, and the skip flash shown on a jump.

use super::{
    ACCENT, Align2, Color32, FontId, Rect, Sense, Status, Stroke, Ui, Vec2, VideoFrame, alpha,
    chapters, egui, fraction, pos2, theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// Whether the moment at `fraction` of the file is already on disk or in mpv's cache,
/// so a preview can be grabbed without new downloading.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "cell index of a fraction in 0..=1, checked non-negative"
)]
pub(super) fn is_loaded(fraction: f32, at: f64, status: &Status, pieces: &[u8]) -> bool {
    let cached = at >= status.position - 2.0 && at <= status.cached_until;
    let cell = (fraction * pieces.len() as f32).floor();
    let on_disk = !pieces.is_empty()
        && cell >= 0.0
        && pieces
            .get(cell as usize)
            .is_some_and(|&fill| fill == u8::MAX);
    cached || on_disk
}

/// How a seek-bar seek is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScrubSeek {
    /// To the nearest keyframe: cheap, for following a drag.
    Fast,
    /// To the exact spot: for a click or letting go.
    Exact,
}

/// Fewest seconds between seeks while dragging.
pub(super) const SCRUB_EVERY_SECS: f64 = 0.1;

/// Whether to seek this frame: exactly on a click or when a drag ends; while
/// dragging, a fast seek at most every [`SCRUB_EVERY_SECS`] and only once the
/// previous one has landed, so seeks never pile up behind the pointer.
pub(super) fn scrub_seek(
    settle: bool,
    dragging: bool,
    seeking: bool,
    since_last: f64,
) -> Option<ScrubSeek> {
    if settle {
        return Some(ScrubSeek::Exact);
    }
    (dragging && !seeking && since_last >= SCRUB_EVERY_SECS).then_some(ScrubSeek::Fast)
}

pub(super) fn seek_bar(ui: &Ui, track: Rect, video: &VideoFrame<'_>, status: &Status) {
    let mpv = video.mpv;
    let hit = track.expand2(vec2(0.0, 10.0));
    let response = ui
        .interact(hit, ui.scope_id().with("seek"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::access::slider(response, t("Seek"));
    let active = ui.ctx().animate_bool_with_time(
        response.id,
        response.hovered() || response.dragged(),
        theme::HOVER_SECS,
    );
    // A thin line that thickens under the pointer.
    let track = track.expand2(vec2(0.0, active));
    let painter = ui.painter();
    painter.rect_filled(track, 3.0, Color32::from_white_alpha(45));
    // Downloaded parts of the file, from the piece map.
    if !video.pieces.is_empty() {
        let cell_width = track.width() / video.pieces.len() as f32;
        for (i, _) in video
            .pieces
            .iter()
            .enumerate()
            .filter(|(_, fill)| **fill == u8::MAX)
        {
            let x = cell_width.mul_add(i as f32, track.left());
            let cell = Rect::from_min_max(
                pos2(x, track.top()),
                pos2((x + cell_width).min(track.right()), track.bottom()),
            );
            painter.rect_filled(cell, 0.0, Color32::from_white_alpha(30));
        }
    }
    let cached = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * fraction(status.cached_until, status.duration),
            track.height(),
        ),
    );
    painter.rect_filled(cached, 3.0, Color32::from_white_alpha(95));
    // While hovering, the part up to the pointer brightens, like a ruler.
    if let Some(pointer) = response.hover_pos() {
        let upto = Rect::from_min_max(
            track.min,
            pos2(pointer.x.clamp(track.left(), track.right()), track.bottom()),
        );
        painter.rect_filled(upto, 3.0, Color32::from_white_alpha(60));
    }
    let played = Rect::from_min_size(
        track.min,
        vec2(
            track.width() * fraction(status.position, status.duration),
            track.height(),
        ),
    );
    painter.rect_filled(played, 3.0, ACCENT);
    painter.circle_filled(
        pos2(played.right(), track.center().y),
        2.0f32.mul_add(active, 6.0),
        ACCENT,
    );
    let last_id = response.id.with("last-scrub-seek");
    let now = ui.input(|i| i.time);
    let since_last = now
        - ui.ctx()
            .data(|d| d.get_temp::<f64>(last_id))
            .unwrap_or(f64::MIN);
    if let Some(pointer) = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos())
        && status.duration > 0.0
        && let Some(kind) = scrub_seek(
            response.clicked() || response.drag_stopped(),
            response.dragged(),
            status.seeking,
            since_last,
        )
    {
        let along = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let target = f64::from(along) * status.duration;
        let local = video
            .state
            .path
            .as_deref()
            .is_none_or(|p| !p.contains("://"));
        let here = local || is_loaded(along, target, status, video.pieces);
        let flags = match kind {
            ScrubSeek::Exact if here => "absolute+exact",
            // Where nothing is loaded yet, the exact moment would mean fetching
            // everything from the keyframe before it first.
            ScrubSeek::Fast | ScrubSeek::Exact => "absolute+keyframes",
        };
        mpv.command("seek", &[&format!("{target:.1}"), flags]);
        ui.ctx().data_mut(|d| d.insert_temp(last_id, now));
    }

    let chapters = if status.duration > 0.0 {
        chapters(video.state)
    } else {
        Vec::new()
    };
    for (time, _) in chapters.iter().filter(|(t, _)| *t > 0.0) {
        let x = f32::mul_add(
            track.width(),
            fraction(*time, status.duration),
            track.left(),
        );
        ui.painter().line_segment(
            [pos2(x, track.top()), pos2(x, track.bottom())],
            Stroke::new(2.0, Color32::from_black_alpha(170)),
        );
    }

    if let Some(pointer) = response.hover_pos()
        && status.duration > 0.0
    {
        let along = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let at = f64::from(along) * status.duration;
        let chapter = chapters
            .iter()
            .rev()
            .find(|(t, _)| *t <= at)
            .map(|(_, title)| title.as_str())
            .filter(|t| meaningful_chapter(t));
        let loaded = is_loaded(along, at, status, video.pieces);
        let thumbnail = if loaded {
            video
                .state
                .path
                .as_deref()
                .and_then(|url| video.thumbnails.request(url, at, ui.ctx()))
        } else {
            None
        };
        preview(
            ui,
            pointer.x,
            track,
            at,
            loaded,
            thumbnail.as_deref(),
            chapter,
        );
    }
}

/// Whether a chapter title says something: many files name chapters by their
/// start time ("00:13:35.231") or just number them, which only repeats the clock.
pub fn meaningful_chapter(title: &str) -> bool {
    let title = title.trim();
    let numbered = title
        .strip_prefix(t("Chapter"))
        .is_some_and(|rest| rest.trim().chars().all(|c| c.is_ascii_digit()));
    !title.is_empty()
        && !numbered
        && !title
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '.' | ' '))
}

/// The floating preview above the seek bar: the chapter name, a white-framed
/// frame from that moment when it is loaded, and a time pill.
pub(super) fn preview(
    ui: &Ui,
    x: f32,
    track: Rect,
    at: f64,
    loaded: bool,
    thumbnail: Option<&std::path::Path>,
    chapter: Option<&str>,
) {
    const SIZE: Vec2 = Vec2::new(240.0, 135.0);
    let left = (x - SIZE.x / 2.0).clamp(track.left(), (track.right() - SIZE.x).max(track.left()));
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        ui.scope_id().with("seek-preview"),
    ));
    let pill_top = track.top() - 52.0;
    let top = if loaded {
        let frame = Rect::from_min_size(pos2(left, pill_top - SIZE.y - 10.0), SIZE);
        painter.rect_filled(frame, theme::RADIUS_MD, theme::bg());
        if let Some(path) = thumbnail {
            // Paint on the preview's own layer: the controls' layer sits below it, so
            // an image drawn there was hidden behind the dark frame.
            let texture = egui::Image::new(crate::artwork::file_uri(path))
                .load_for_size(ui.ctx(), frame.size())
                .ok()
                .and_then(|poll| poll.texture_id());
            if let Some(texture) = texture {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.add(
                    egui::epaint::RectShape::filled(frame, 10, Color32::WHITE)
                        .with_texture(texture, uv),
                );
            }
        } else {
            painter.circle_stroke(
                frame.center(),
                11.0,
                Stroke::new(2.0, Color32::from_white_alpha(90)),
            );
        }
        painter.rect_stroke(
            frame,
            theme::RADIUS_MD,
            Stroke::new(2.0, Color32::WHITE),
            egui::StrokeKind::Outside,
        );
        frame.top()
    } else {
        pill_top
    };
    if let Some(chapter) = chapter {
        painter.text(
            pos2(left + SIZE.x / 2.0, top - 8.0),
            Align2::CENTER_BOTTOM,
            chapter,
            FontId::proportional(14.0),
            Color32::WHITE,
        );
    }
    let label = if loaded {
        theme::format_time(at)
    } else {
        tf(format!("{} · not downloaded yet", theme::format_time(at)))
    };
    let galley = painter.layout_no_wrap(label, FontId::proportional(14.0), Color32::WHITE);
    let pill = Rect::from_center_size(
        pos2(left + SIZE.x / 2.0, pill_top + 16.0),
        galley.size() + vec2(28.0, 14.0),
    );
    painter.rect_filled(pill, pill.height() / 2.0, theme::glass(200));
    painter.galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// Seconds the arrow keys skip.
pub(super) const SKIP_SECS: f64 = 5.0;
/// How long the skip ripple stays on screen after the last press.
pub(super) const FLASH_SECS: f64 = 0.75;

/// The last arrow-key skip, for the ripple on that side of the video.
#[derive(Clone, Copy)]
pub(super) struct SkipFlash {
    pub(super) forward: bool,
    /// Seconds skipped by presses in a row in this direction.
    pub(super) total: f64,
    /// When the first and the latest press of the row happened.
    pub(super) first: f64,
    pub(super) last: f64,
}

/// How long subtitles stay on after a short jump back.
const CATCH_UP_SECS: f64 = 10.0;
/// A jump back of more than this is for another scene, not for a missed line.
const CATCH_UP_MOST: f64 = 30.0;

/// Shows subtitles for a few seconds after a short jump back, when they are off
/// and the viewer wants that: usually a line was missed.
pub(super) fn catch_up_subtitles(ctx: &egui::Context, video: &VideoFrame<'_>) {
    let id = egui::Id::NULL.with("sajilo-catch-up-subtitles");
    let now = ctx.input(|i| i.time);
    // The track switched on, and until when.
    let on: Option<(i64, f64)> = ctx.data(|d| d.get_temp(id));
    let jump = ctx
        .data(|d| d.get_temp::<SkipFlash>(flash_id()))
        .filter(|f| !f.forward && f.total <= CATCH_UP_MOST && now - f.last < 0.3);
    if let Some((track, until)) = on {
        if video.state.sid.is_some_and(|showing| showing != track)
            && now > until - CATCH_UP_SECS + 1.0
        {
            // The viewer chose something else meanwhile.
            ctx.data_mut(|d| d.remove::<(i64, f64)>(id));
        } else if jump.is_some() {
            ctx.data_mut(|d| d.insert_temp(id, (track, now + CATCH_UP_SECS)));
        } else if now >= until {
            video.mpv.set_property("sid", "no");
            ctx.data_mut(|d| d.remove::<(i64, f64)>(id));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
        }
        return;
    }
    if jump.is_none() || !video.catch_up || video.state.sid.is_some() {
        return;
    }
    let spoken = video
        .state
        .tracks
        .iter()
        .find(|t| t.kind == torrent::player::TrackKind::Audio && t.selected)
        .map(|t| t.lang.as_str())
        .unwrap_or_default();
    let subtitles = || {
        video
            .state
            .tracks
            .iter()
            .filter(|t| t.kind == torrent::player::TrackKind::Subtitle && !t.forced)
    };
    // In the language spoken when there are some, else the first.
    let track = subtitles()
        .find(|t| !spoken.is_empty() && t.lang.get(..2) == spoken.get(..2))
        .or_else(|| subtitles().next());
    if let Some(track) = track {
        video.mpv.set_property("sid", track.id);
        ctx.data_mut(|d| d.insert_temp(id, (track.id, now + CATCH_UP_SECS)));
    }
}

pub(super) fn flash_id() -> egui::Id {
    egui::Id::NULL.with("sajilo-skip-flash")
}

pub(super) fn note_skip(ctx: &egui::Context, forward: bool, secs: f64, now: f64) {
    ctx.data_mut(|d| {
        let previous = d
            .get_temp::<SkipFlash>(flash_id())
            .filter(|f| f.forward == forward && now - f.last < FLASH_SECS);
        let flash = previous.map_or(
            SkipFlash {
                forward,
                total: secs,
                first: now,
                last: now,
            },
            |f| SkipFlash {
                total: f.total + secs,
                last: now,
                ..f
            },
        );
        d.insert_temp(flash_id(), flash);
    });
    ctx.request_repaint();
}

/// YouTube-style skip feedback: a soft half-circle on the side that was skipped
/// toward, with three chevrons lighting up in turn and the seconds skipped.
#[expect(clippy::cast_possible_truncation, reason = "animation fractions")]
pub(super) fn seek_flash(ui: &Ui, rect: Rect) {
    let Some(flash) = ui.ctx().data(|d| d.get_temp::<SkipFlash>(flash_id())) else {
        return;
    };
    let now = ui.input(|i| i.time);
    let since_last = now - flash.last;
    if since_last >= FLASH_SECS {
        ui.ctx().data_mut(|d| d.remove::<SkipFlash>(flash_id()));
        return;
    }
    ui.ctx().request_repaint();
    let appear = ((now - flash.first) / 0.12).clamp(0.0, 1.0) as f32;
    let vanish = ((FLASH_SECS - since_last) / 0.25).clamp(0.0, 1.0) as f32;
    let fade = appear.min(vanish);

    let side_width = rect.width() * 0.36;
    let side = if flash.forward {
        Rect::from_min_max(pos2(rect.right() - side_width, rect.top()), rect.max)
    } else {
        Rect::from_min_max(rect.min, pos2(rect.left() + side_width, rect.bottom()))
    };
    let painter = ui.painter_at(side);
    // A big circle whose inner edge bulges into the video.
    let radius = rect.height().max(side_width) * 0.9;
    let center_x = if flash.forward {
        side.left() + radius
    } else {
        side.right() - radius
    };
    let grow = 0.15f32.mul_add(appear, 0.85);
    painter.circle_filled(
        pos2(center_x, rect.center().y),
        radius * grow,
        Color32::from_white_alpha(alpha(26.0 * fade)),
    );

    // Three chevrons, lit one after another in the skip direction.
    let mid = side.center();
    let phase = ((now - flash.first) / 0.16) as f32 % 3.0;
    for i in 0..3u8 {
        let slot = f32::from(i);
        let order = if flash.forward { slot } else { 2.0 - slot };
        let lit = (1.0 - (phase - order).abs()).max(0.0);
        let x = (slot - 1.0).mul_add(16.0, mid.x);
        let y = mid.y - 14.0;
        let (tip, back) = if flash.forward {
            (7.0, -7.0)
        } else {
            (-7.0, 7.0)
        };
        let shade = 0.65f32.mul_add(lit, 0.35) * fade;
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(x + back, y - 8.0),
                pos2(x + tip, y),
                pos2(x + back, y + 8.0),
            ],
            Color32::WHITE.gamma_multiply(shade),
            Stroke::NONE,
        ));
    }
    painter.text(
        mid + vec2(0.0, 16.0),
        Align2::CENTER_CENTER,
        if flash.total < 60.0 {
            tf(format!("{:.0} seconds", flash.total))
        } else {
            theme::format_time(flash.total)
        },
        FontId::proportional(15.0),
        Color32::WHITE.gamma_multiply(fade),
    );
}
