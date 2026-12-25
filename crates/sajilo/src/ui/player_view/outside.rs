//! The menu page that opens the video in IINA, VLC or another player here.

use super::{Icon, Ui, VideoFrame, menu_card};
use crate::ui::i18n::t;
use crate::ui::notices;
use crate::ui::player_menu::action_row;
use std::sync::Arc;
use torrent::outside::{Outside, players};

/// The players on this computer, looked for once.
fn installed(ui: &Ui) -> Arc<Vec<Outside>> {
    let id = eframe::egui::Id::NULL.with("outside-players");
    let known: Option<Arc<Vec<Outside>>> = ui.data(|d| d.get_temp(id));
    known.unwrap_or_else(|| {
        let found = Arc::new(players());
        ui.data_mut(|d| d.insert_temp(id, Arc::clone(&found)));
        found
    })
}

/// Whether there is another player to open.
pub fn any(ui: &Ui) -> bool {
    !installed(ui).is_empty()
}

pub fn rows(ui: &mut Ui, video: &VideoFrame<'_>) {
    let found = installed(ui);
    menu_card(ui, |ui| {
        for player in found.iter() {
            if action_row(ui, Icon::ExternalLink, player.name, &[]).clicked() {
                open(ui, video, player);
                ui.close();
            }
        }
    });
}

fn open(ui: &Ui, video: &VideoFrame<'_>, player: &Outside) {
    let Some(source) = video.state.path.as_deref() else {
        notices::say(ui.ctx(), t("The video isn't ready yet."));
        return;
    };
    match player.open(source, video.state.position) {
        Ok(()) => video.mpv.set_property("pause", true),
        Err(e) => notices::say(ui.ctx(), &format!("{e:#}")),
    }
}
