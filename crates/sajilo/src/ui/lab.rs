//! Lab page: compare prefetch strategies by startup time and stalls.

use eframe::egui::{self, Grid, RichText, Ui};
use torrent::controller::Snapshot;
use torrent::lab::INSTANT_MS;
use torrent::library::Settings;

use super::Action;
use super::charts;
use super::theme::{self, ACCENT, GOOD, MARGIN, MUTED, SURFACE};

/// Prefetch strategies offered as one-click presets: (label, lookahead, whole show).
const PRESETS: &[(&str, usize, bool)] = &[
    ("On demand", 0, false),
    ("Next 1", 1, false),
    ("Next 2", 2, false),
    ("Next 5", 5, false),
    ("Whole show", 2, true),
];

pub fn show(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let lab = &snap.lab;
    let width = 2.0f32.mul_add(-MARGIN, ui.available_width()).min(1100.0);
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.add_space(MARGIN);
        ui.vertical(|ui| {
            ui.set_max_width(width);
            ui.label(RichText::new("Prefetch Lab").size(34.0).strong());
            ui.label(
                RichText::new(
                    "Each playback is measured: time from Play to the first frame, and how often the video stopped to wait for data. \
                     Switch strategy, watch a few episodes, and compare.",
                )
                .size(15.0)
                .color(MUTED),
            );
            ui.add_space(16.0);

            section(ui, "Strategy");
            ui.horizontal(|ui| {
                for (label, lookahead, whole) in PRESETS {
                    let active = lab.current_strategy == *label;
                    let button = egui::Button::new(RichText::new(*label).size(14.0).color(if active { egui::Color32::BLACK } else { theme::TEXT }))
                        .fill(if active { ACCENT } else { SURFACE });
                    if ui.add(button).clicked() && !active {
                        let settings = Settings { lookahead: *lookahead, prefetch_whole_show: *whole, ..snap.settings.clone() };
                        actions.push(Action::UpdateSettings(settings));
                    }
                }
            });
            ui.label(
                RichText::new(format!(
                    "Active: {}. On demand downloads only what is playing; Next N keeps N upcoming episodes downloading; Whole show fetches everything left.",
                    lab.current_strategy
                ))
                .size(12.0)
                .color(MUTED),
            );
            ui.add_space(20.0);

            if lab.summary.is_empty() {
                section(ui, "Results");
                ui.label(RichText::new("No playbacks recorded yet. Play something to collect the first measurement.").color(MUTED));
                return;
            }

            section(ui, "Median time to first frame");
            let bars: Vec<(String, Option<f64>)> = lab
                .summary
                .iter()
                .map(|s| (s.strategy.clone(), s.median_startup_ms.map(|ms| ms as f64)))
                .collect();
            charts::bar_chart(ui, &bars, "ms", width);
            ui.add_space(20.0);

            section(ui, "By strategy");
            Grid::new("lab_summary").striped(true).num_columns(7).spacing([24.0, 8.0]).show(ui, |ui| {
                for h in ["Strategy", "Plays", "Median start", "90th pct start", &format!("Under {:.1} s", INSTANT_MS as f64 / 1000.0), "On disk at Play", "Stalls / hour"] {
                    ui.label(RichText::new(h).strong().size(13.0));
                }
                ui.end_row();
                for s in &lab.summary {
                    ui.label(&s.strategy);
                    ui.label(s.plays.to_string());
                    ui.label(ms(s.median_startup_ms));
                    ui.label(ms(s.p90_startup_ms));
                    ui.label(format!("{:.0}%", s.instant_share * 100.0));
                    ui.label(format!("{:.0}%", s.mean_ready_fraction * 100.0));
                    ui.label(format!("{:.1}", s.stalls_per_hour));
                    ui.end_row();
                }
            });
            ui.add_space(20.0);

            section(ui, "Recent playbacks");
            Grid::new("lab_recent").striped(true).num_columns(7).spacing([20.0, 6.0]).show(ui, |ui| {
                for h in ["Title", "Episode", "Strategy", "On disk", "Start", "Stalls", "Watched"] {
                    ui.label(RichText::new(h).strong().size(13.0));
                }
                ui.end_row();
                for r in &lab.recent {
                    ui.add(egui::Label::new(&r.title).truncate());
                    ui.label(&r.episode);
                    ui.label(if r.hover_prefetched { format!("{} · hover", r.strategy) } else { r.strategy.clone() });
                    ui.label(format!("{:.0}%", r.ready_fraction * 100.0));
                    let fast = r.startup_ms.is_some_and(|v| v <= INSTANT_MS);
                    ui.label(RichText::new(ms(r.startup_ms)).color(if fast { GOOD } else { theme::TEXT }));
                    ui.label(if r.stalls == 0 { "0".to_owned() } else { format!("{} ({:.0} s)", r.stalls, r.stall_secs) });
                    ui.label(theme::format_time(r.watched_secs));
                    ui.end_row();
                }
            });
            ui.add_space(12.0);
            ui.label(RichText::new(format!("Raw data (JSON Lines): {}", lab.log_path)).size(12.0).color(MUTED));
            ui.add_space(40.0);
        });
    });
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(19.0).strong());
    ui.add_space(4.0);
}

fn ms(value: Option<u64>) -> String {
    value.map_or_else(
        || "—".to_owned(),
        |v| {
            if v >= 1000 {
                format!("{:.1} s", v as f64 / 1000.0)
            } else {
                format!("{v} ms")
            }
        },
    )
}
