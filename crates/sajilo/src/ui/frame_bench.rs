//! Frame-time benchmark for plan item 2: lays out Home and Library with a
//! 500-title library, headless, and reports how long a frame takes.
//!
//! Run it in release, where the numbers mean something:
//! `cargo test -p sajilo --release frame_bench -- --ignored --nocapture`

use super::stats::{FRAME_BUDGET_MS, FrameTimes};
use super::{Action, home, library};
use eframe::egui;
use std::time::Instant;
use torrent::controller::{Snapshot, TitleView};
use torrent::library::TitleKind;

const TITLES: usize = 500;
const FRAMES: usize = 120;

fn big_library() -> Snapshot {
    let titles: Vec<TitleView> = (0..TITLES)
        .map(|i| TitleView {
            id: format!("tt{i:07}"),
            kind: if i % 3 == 0 {
                TitleKind::Movie
            } else {
                TitleKind::Series
            },
            name: format!("A title with a fairly long name number {i}"),
            year: Some(2000 + u16::try_from(i % 25).unwrap_or(0)),
            overview: "Somebody does something somewhere, and it matters.".to_owned(),
            poster_url: Some(format!("https://image.example/{i}.jpg")),
            added_at: 1_700_000_000 + i as u64,
            last_watched_at: if i % 4 == 0 {
                1_700_100_000 + i as u64
            } else {
                0
            },
            watchlist: i % 5 == 0,
            favorite: i % 7 == 0,
            ..TitleView::default()
        })
        .collect();
    Snapshot {
        titles: titles.into(),
        ready: true,
        ..Snapshot::default()
    }
}

/// Frame times for `page`, after a few warm-up frames.
fn measure(page: impl Fn(&mut egui::Ui, &Snapshot, &mut Vec<Action>)) -> FrameTimes {
    let ctx = egui::Context::default();
    let snap = big_library();
    let mut times = FrameTimes::default();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 900.0),
        )),
        ..egui::RawInput::default()
    };
    for frame in 0..FRAMES + 10 {
        let started = Instant::now();
        let mut output = ctx.run_ui(input(), |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let mut actions = Vec::new();
                page(ui, &snap, &mut actions);
            });
        });
        if frame >= 10 {
            times.push(started.elapsed());
        }
        output.textures_delta.clear();
    }
    times
}

#[test]
#[ignore = "a benchmark: run in release with --ignored --nocapture"]
fn frame_bench() {
    for (name, times) in [
        ("Home", measure(home::show)),
        ("Library", measure(library::show)),
    ] {
        let s = times.summary().unwrap_or_default();
        println!(
            "{name:8} {} ({TITLES} titles, budget {FRAME_BUDGET_MS} ms)",
            s.line()
        );
    }
}
