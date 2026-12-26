//! The card that comes up when a video downloads slower than it plays: wait
//! and watch without stops, switch to a lighter version, or play on.

use super::{Color32, FontId, Icon, PlayerAction, Rect, Ui, egui, icons, pos2, theme, vec2};
use crate::ui::i18n::{t, tf};
use crate::ui::launch::wait_words;
use torrent::controller::{PaceChoice, PaceView};

/// `720p, 1.2 GB`, as much of it as is known.
fn version_words(candidate: &torrent::streams::Candidate) -> String {
    let size = candidate.size.map(theme::format_bytes);
    [candidate.quality.clone(), size]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the card says.
fn headline(pace: &PaceView) -> String {
    let wait = pace.wait_secs.and_then(wait_words);
    match (pace.waiting, wait) {
        (true, Some(wait)) => tf(format!("Getting ahead: it plays by itself in {wait}")),
        (true, None) => t("Getting ahead: it plays by itself soon").to_owned(),
        (false, Some(wait)) => tf(format!(
            "This downloads slower than it plays. Wait {wait} to watch without stops?"
        )),
        (false, None) => t("This downloads slower than it plays.").to_owned(),
    }
}

/// Draws the card above the controls, which are `controls` (0 to 1) shown.
pub(in crate::ui) fn pace_card(
    ui: &mut Ui,
    rect: Rect,
    pace: &PaceView,
    controls: f32,
    actions: &mut Vec<PlayerAction>,
) {
    let width = (rect.width() - 48.0).min(430.0);
    let lift = 96.0f32.mul_add(controls, 28.0);
    let text = ui.painter().layout(
        headline(pace),
        FontId::proportional(14.0),
        Color32::WHITE,
        width - 32.0,
    );
    let height = text.size().y + 76.0;
    let card = Rect::from_min_size(
        pos2(rect.left() + 24.0, rect.bottom() - lift - height),
        vec2(width, height),
    );
    ui.painter()
        .rect_filled(card, theme::RADIUS_LG, Color32::from_black_alpha(215));
    ui.painter()
        .galley(card.min + vec2(16.0, 14.0), text, Color32::WHITE);
    let row = Rect::from_min_max(
        pos2(card.left() + 16.0, card.bottom() - 48.0),
        pos2(card.right() - 16.0, card.bottom() - 14.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 8.0;
    if !pace.waiting
        && theme::pill(&mut child, &icons::with_label(Icon::Pause, t("Wait")), true).clicked()
    {
        actions.push(PlayerAction::Pace(PaceChoice::Wait));
    }
    if let Some(lighter) = &pace.lighter {
        let words = version_words(&lighter.1);
        let response = theme::pill(&mut child, t("Lighter version"), false);
        if response.on_hover_text(words).clicked() {
            actions.push(PlayerAction::PlayLighter);
        }
    }
    let on = if pace.waiting {
        t("Play now")
    } else {
        t("Keep playing")
    };
    if theme::pill(&mut child, on, false).clicked() {
        actions.push(PlayerAction::Pace(PaceChoice::PlayNow));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_says_how_long_and_what_happens() {
        let mut pace = PaceView {
            waiting: false,
            wait_secs: Some(170),
            lighter: None,
        };
        assert!(headline(&pace).contains("about 3 minutes"));
        pace.waiting = true;
        assert!(headline(&pace).starts_with("Getting ahead"));
        pace.wait_secs = None;
        assert!(headline(&pace).ends_with("soon"));
    }
}
