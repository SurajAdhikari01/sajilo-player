//! Sharing add-ons with friends: a `sajilo://addons` link that carries only the
//! add-ons' manifest URLs (never history, library or keys), and the dialog that
//! asks before installing what such a link offers.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, Align2, RichText, Ui};
use torrent::controller::{AddonsView, Command};

use super::SajiloApp;
use super::icons::{self, Icon};
use super::theme;

/// The manifest URLs a received link may install: https and plain, as
/// [`torrent::addon::shareable_url`] allows, without repeats.
pub fn offered_urls(urls: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for url in urls {
        let Some(url) = torrent::addon::manifest_url(&url)
            .ok()
            .and_then(|u| torrent::addon::shareable_url(&u, false))
        else {
            continue;
        };
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// "Share my add-ons": copies a link that installs the shareable add-ons, and
/// names the ones left out.
pub fn share_block(ui: &mut Ui, view: &AddonsView) {
    if view.installed.is_empty() {
        return;
    }
    let urls: Vec<String> = view
        .installed
        .iter()
        .filter(|a| a.enabled)
        .filter_map(|a| a.share_url.clone())
        .collect();
    let left_out: Vec<&str> = view
        .installed
        .iter()
        .filter(|a| a.enabled && a.share_url.is_none())
        .map(|a| a.name.as_str())
        .collect();
    ui.add_space(6.0);
    let copied_id = egui::Id::NULL.with("addons-link-copied");
    ui.horizontal(|ui| {
        let button = theme::Btn::new(
            &icons::with_label(Icon::Share2, t("Share my add-ons")),
            theme::Kind::Secondary,
        )
        .enabled(!urls.is_empty())
        .show(ui)
        .on_hover_text(t(
            "Copies a link that adds these add-ons to a friend's Sajilo. Only the add-ons go \
             in it: nothing you've watched, your library or your keys.",
        ));
        if button.clicked() {
            ui.ctx().copy_text(torrent::deeplink::addons_link(&urls));
            // Read the clock before `data_mut`: both lock the context.
            let now = ui.input(|i| i.time);
            ui.data_mut(|d| d.insert_temp(copied_id, now));
        }
        let copied: Option<f64> = ui.data(|d| d.get_temp(copied_id));
        if copied.is_some_and(|at| ui.input(|i| i.time) - at < 2.5) {
            ui.label(
                RichText::new(tf(format!("Link copied ({} add-ons)", urls.len())))
                    .size(12.5)
                    .color(theme::good()),
            );
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
    });
    if !left_out.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "Not in the link: {}. Their links hold your settings or keys, so your friend sets those up on their own.",
                    left_out.join(", ")
                ))
                .size(12.0)
                .color(theme::muted()),
            )
            .wrap(),
        );
    }
}

impl SajiloApp {
    /// Asks before installing the add-ons a `sajilo://addons` link offers.
    pub(super) fn addon_offer_dialog(&mut self, ctx: &egui::Context) {
        let Some(urls) = self.addon_offer.clone() else {
            return;
        };
        let mut choice = None;
        egui::Window::new(t("Add these add-ons?"))
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.label("A link offers to add:");
                ui.add_space(4.0);
                for url in &urls {
                    ui.label(RichText::new(url).monospace().size(12.5));
                }
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            t("Sajilo doesn't check add-ons. Add them only if you trust whoever sent the link; you can remove them in Settings."),
                        )
                        .size(12.5)
                        .color(theme::muted()),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if theme::Btn::new(t("Add"), theme::Kind::Primary).show(ui).clicked() {
                        choice = Some(true);
                    }
                    if theme::Btn::new(t("Not now"), theme::Kind::Quiet)
                        .show(ui)
                        .clicked()
                    {
                        choice = Some(false);
                    }
                });
            });
        match choice {
            Some(true) => {
                self.addon_offer = None;
                for url in urls {
                    self.send(Command::InstallAddon {
                        url,
                        allow_local: false,
                    });
                }
                self.toast = Some((
                    t("Adding the add-ons; they show up in Settings → Add-ons.").to_owned(),
                    std::time::Instant::now(),
                ));
            }
            Some(false) => self.addon_offer = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_plain_https_add_ons_once() {
        let urls = offered_urls(vec![
            "https://torrentio.strem.fun/manifest.json".to_owned(),
            "stremio://torrentio.strem.fun/manifest.json".to_owned(),
            "https://torrentio.strem.fun/realdebrid=KEY/manifest.json".to_owned(),
            "http://192.168.1.2/manifest.json".to_owned(),
            "file:///etc/passwd".to_owned(),
        ]);
        assert_eq!(urls, vec!["https://torrentio.strem.fun/manifest.json"]);
    }
}
