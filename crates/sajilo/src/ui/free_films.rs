//! Blender's open movies: free and legal, so a new viewer can watch something
//! before setting anything up.

use crate::ui::i18n::t;
use eframe::egui::{RichText, Ui};
use torrent::controller::StreamRequest;
use torrent::discovery::TitleCard;
use torrent::library::{MOVIE_KEY, TitleKind};
use torrent::streams::{Candidate, Source};

use super::icons::{self, Icon};
use super::{Action, theme};

struct Film {
    name: &'static str,
    year: u16,
    minutes: u8,
    imdb: &'static str,
    infohash: &'static str,
}

const FILMS: &[Film] = &[
    Film {
        name: "Big Buck Bunny",
        year: 2008,
        minutes: 10,
        imdb: "tt1254207",
        infohash: "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c",
    },
    Film {
        name: "Sintel",
        year: 2010,
        minutes: 15,
        imdb: "tt1727587",
        infohash: "08ada5a7a6183aae1e09d831df6748d566095a10",
    },
];

/// The film as a stream picked by hand: what to watch, and from where.
fn stream(film: &Film) -> (StreamRequest, Candidate) {
    let card = TitleCard {
        id: film.imdb.to_owned(),
        kind: TitleKind::Movie,
        name: film.name.to_owned(),
        year: Some(film.year),
        ..TitleCard::default()
    };
    let link = format!(
        "magnet:?xt=urn:btih:{}&dn={}",
        film.infohash,
        film.name.replace(' ', "+")
    );
    (
        StreamRequest {
            title: card.to_title(),
            video_key: MOVIE_KEY.to_owned(),
            auto_play: false,
        },
        Candidate {
            title: format!("{} ({})", film.name, film.year),
            detail: t("Free from the Blender Foundation").to_owned(),
            sources: vec!["Blender Foundation".to_owned()],
            source: Source::Torrent {
                infohash: Some(film.infohash.to_owned()),
                link,
                file_idx: None,
                trackers: Vec::new(),
                season_pack: false,
            },
            quality: None,
            size: None,
            seeders: None,
            local: false,
            from_addon: false,
            from_indexer: false,
            binge_group: None,
            rejected: None,
            blocked: None,
            why_won: None,
        },
    )
}

/// One button per film. Returns what to do when one is clicked.
pub fn buttons(ui: &mut Ui) -> Option<Action> {
    let mut chosen = None;
    for film in FILMS {
        let label = format!("{} · {} min", film.name, film.minutes);
        if theme::secondary_button(ui, &icons::with_label(Icon::Play, &label)).clicked() {
            let (request, candidate) = stream(film);
            chosen = Some(Action::PlayStream {
                request: Box::new(request),
                candidate: Box::new(candidate),
            });
        }
    }
    chosen
}

/// The line that introduces the buttons.
pub fn heading(ui: &mut Ui) {
    ui.label(
        RichText::new(t("Or watch a free film right now"))
            .size(13.0)
            .color(theme::muted()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_starts_as_a_movie_from_its_own_torrent() {
        for film in FILMS {
            assert_eq!(film.infohash.len(), 40);
            let (request, candidate) = stream(film);
            assert_eq!(request.video_key, MOVIE_KEY);
            assert_eq!(request.title.kind, TitleKind::Movie);
            assert!(candidate.key().contains(film.infohash));
        }
    }
}
