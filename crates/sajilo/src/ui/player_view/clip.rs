//! The Clip page of the player's menu: the last seconds as a video or a GIF.

use super::menu_card;
use super::{Icon, Ui, VideoFrame};
use crate::ui::i18n::{t, tf};
use crate::ui::notices;
use crate::ui::player_menu::action_row;
use torrent::clip::{Cut, place};

/// What can be cut: the row, its seconds, and the kind of file.
const CHOICES: [(Icon, &str, f64, &str); 4] = [
    (Icon::Clapperboard, "Last 10 seconds", 10.0, "mp4"),
    (Icon::Clapperboard, "Last 30 seconds", 30.0, "mp4"),
    (Icon::Clapperboard, "Last minute", 60.0, "mp4"),
    (Icon::Image, "Last 6 seconds as a GIF", 6.0, "gif"),
];

pub fn rows(ui: &mut Ui, video: &VideoFrame<'_>) {
    menu_card(ui, |ui| {
        for (icon, label, secs, extension) in CHOICES {
            if action_row(ui, icon, label, &[]).clicked() {
                start(ui, video, secs, extension);
                ui.close();
            }
        }
    });
}

/// Cuts on a thread of its own and says when it is done.
fn start(ui: &Ui, video: &VideoFrame<'_>, secs: f64, extension: &'static str) {
    let ctx = ui.ctx().clone();
    let Some(cut) = Cut::last(video.state, secs, video.output_delay()) else {
        notices::say(&ctx, t("Nothing to cut yet: let it play for a moment."));
        return;
    };
    let name = video.heading.episode.as_ref().map_or_else(
        || video.heading.title.clone(),
        |episode| format!("{} {episode}", video.heading.title),
    );
    notices::say(&ctx, t("Making your clip…"));
    let cutting = std::thread::Builder::new()
        .name("clip".to_owned())
        .spawn(move || {
            let saved = place(&name, extension).and_then(|path| {
                cut.save(&path)?;
                Ok(path)
            });
            let said = match saved {
                Ok(path) => tf(format!("Clip saved: {}", path.display())),
                Err(e) => tf(format!("Couldn't make the clip: {e:#}")),
            };
            notices::say(&ctx, &said);
        });
    if let Err(e) = cutting {
        notices::say(ui.ctx(), &tf(format!("Couldn't make the clip: {e}")));
    }
}
