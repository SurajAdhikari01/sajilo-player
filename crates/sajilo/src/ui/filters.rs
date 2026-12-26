//! Narrowing a list of titles: movies or series, genre, years, rating and what is
//! already in the library, and the order they show in. Shared by Search and
//! the genre pages.

use crate::ui::i18n::{t, tf};
use eframe::egui::{self, RichText, Ui};
use torrent::discovery::TitleCard;
use torrent::library::TitleKind;

use super::icons::{self, Icon};
use super::theme;

/// What kind of thing shows.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum What {
    #[default]
    All,
    Movies,
    Series,
    /// Channels only.
    Live,
}

impl What {
    pub const fn keeps(self, kind: TitleKind) -> bool {
        matches!(
            (self, kind),
            (Self::All, _) | (Self::Movies, TitleKind::Movie) | (Self::Series, TitleKind::Series)
        )
    }
}

/// When a title came out.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Years {
    #[default]
    Any,
    /// The ten years from this one.
    Decade(u16),
    /// Before the first decade listed.
    Older,
}

/// The first decade with an entry of its own.
const FIRST_DECADE: u16 = 1970;

impl Years {
    fn label(self) -> String {
        match self {
            Self::Any => t("Any year").to_owned(),
            Self::Decade(from) => format!("{from}s"),
            Self::Older => tf(format!("Before {FIRST_DECADE}")),
        }
    }

    fn keeps(self, year: Option<u16>) -> bool {
        match (self, year) {
            (Self::Any, _) => true,
            (Self::Decade(from), Some(year)) => (from..from + 10).contains(&year),
            (Self::Older, Some(year)) => year < FIRST_DECADE,
            (_, None) => false,
        }
    }

    /// The entry a year belongs to.
    const fn of(year: u16) -> Self {
        if year < FIRST_DECADE {
            Self::Older
        } else {
            Self::Decade(year / 10 * 10)
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Order {
    /// As ranked for the search, or by popularity.
    #[default]
    Best,
    Newest,
    TopRated,
    Name,
}

impl Order {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Best, "Best match"),
        (Self::Newest, "Newest"),
        (Self::TopRated, "Top rated"),
        (Self::Name, "A\u{2013}Z"),
    ];

    fn label(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(o, _)| *o == self)
            .map_or("", |(_, name)| name)
    }
}

/// The lowest ratings offered, in tenths; 0 is any.
const RATINGS: [(u8, &str); 5] = [
    (0, "Any rating"),
    (60, "\u{2605} 6 and up"),
    (70, "\u{2605} 7 and up"),
    (80, "\u{2605} 8 and up"),
    (90, "\u{2605} 9 and up"),
];

/// A title in a list, and whether the library has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hit {
    pub card: TitleCard,
    pub mine: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Filter {
    pub what: What,
    pub genre: Option<&'static str>,
    pub years: Years,
    /// Lowest rating, in tenths.
    pub rating: u8,
    /// Only what is in the library.
    pub mine: bool,
    pub order: Order,
}

impl Filter {
    /// Everything but the kind, which has counts of its own.
    fn fits(self, hit: &Hit) -> bool {
        self.genre.is_none_or(|g| hit.card.genres.contains(&g))
            && self.years.keeps(hit.card.year)
            && (self.rating == 0 || hit.card.rating.is_some_and(|r| r >= self.rating))
            && (!self.mine || hit.mine)
    }

    fn keeps(self, hit: &Hit) -> bool {
        self.what.keeps(hit.card.kind) && self.fits(hit)
    }

    /// The hits that fit, in the chosen order.
    pub fn apply(self, hits: &[Hit]) -> Vec<&Hit> {
        let mut kept: Vec<&Hit> = hits.iter().filter(|h| self.keeps(h)).collect();
        match self.order {
            Order::Best => {}
            Order::Newest => kept.sort_by_key(|h| std::cmp::Reverse(h.card.year)),
            Order::TopRated => kept.sort_by_key(|h| std::cmp::Reverse(h.card.rating)),
            Order::Name => kept.sort_by_cached_key(|h| h.card.name.to_lowercase()),
        }
        kept
    }

    /// Something beyond the kind and the order is chosen.
    pub fn narrowed(self) -> bool {
        self.genre.is_some() || self.years != Years::Any || self.rating > 0 || self.mine
    }

    /// The kind and order kept, the rest cleared.
    pub fn cleared(self) -> Self {
        Self {
            what: self.what,
            order: self.order,
            ..Self::default()
        }
    }
}

/// The genres and years found among `hits`, with how many of each: the
/// commonest genre and the latest years first.
fn choices(hits: &[Hit], what: What) -> (Vec<(&'static str, usize)>, Vec<Years>) {
    let mut genres: Vec<(&'static str, usize)> = Vec::new();
    let mut decades: Vec<u16> = Vec::new();
    let mut older = false;
    for hit in hits.iter().filter(|h| what.keeps(h.card.kind)) {
        for genre in &hit.card.genres {
            match genres.iter_mut().find(|(g, _)| g == genre) {
                Some((_, n)) => *n += 1,
                None => genres.push((genre, 1)),
            }
        }
        match hit.card.year.map(Years::of) {
            Some(Years::Decade(from)) if !decades.contains(&from) => decades.push(from),
            Some(Years::Older) => older = true,
            _ => {}
        }
    }
    genres.sort_by_key(|(name, n)| (std::cmp::Reverse(*n), *name));
    decades.sort_unstable_by(|a, b| b.cmp(a));
    let mut years: Vec<Years> = decades.into_iter().map(Years::Decade).collect();
    if older {
        years.push(Years::Older);
    }
    (genres, years)
}

/// The filters over a list: kinds with their counts (Live TV when `channels`
/// match too), then genre, years, rating, the library and the order.
pub fn bar(ui: &mut Ui, id: egui::Id, hits: &[Hit], channels: usize, filter: &mut Filter) {
    let count = |what: What| {
        hits.iter()
            .filter(|h| what.keeps(h.card.kind) && filter.fits(h))
            .count()
    };
    let (movies, series) = (count(What::Movies), count(What::Series));
    let mut kinds = vec![
        (What::All, tf(format!("All  {}", movies + series))),
        (What::Movies, tf(format!("Movies  {movies}"))),
        (What::Series, tf(format!("Series  {series}"))),
    ];
    if channels > 0 || filter.what == What::Live {
        kinds.push((What::Live, tf(format!("Live TV  {channels}"))));
    }
    let labels: Vec<String> = kinds.iter().map(|(_, label)| label.clone()).collect();
    let selected = kinds
        .iter()
        .position(|(w, _)| *w == filter.what)
        .unwrap_or(0);
    ui.horizontal_wrapped(|ui| {
        theme::control_style(ui);
        ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
        if let Some(i) = theme::segmented_tabs(
            ui,
            id.with("kinds"),
            &labels,
            selected,
            false,
            true,
            0.0,
            theme::CONTROL_H,
        ) {
            filter.what = kinds[i].0;
        }
        if filter.what == What::Live {
            return;
        }
        let (genres, years) = choices(hits, filter.what);
        if !genres.is_empty() || filter.genre.is_some() {
            let shown = filter.genre.unwrap_or_else(|| t("Any genre"));
            combo(ui, id.with("genre"), shown, |ui| {
                ui.selectable_value(&mut filter.genre, None, t("Any genre"));
                for (name, n) in genres {
                    ui.selectable_value(&mut filter.genre, Some(name), format!("{name}  {n}"));
                }
            });
        }
        if years.len() > 1 || filter.years != Years::Any {
            combo(ui, id.with("years"), &filter.years.label(), |ui| {
                ui.selectable_value(&mut filter.years, Years::Any, Years::Any.label());
                for option in years {
                    ui.selectable_value(&mut filter.years, option, option.label());
                }
            });
        }
        let rating = RATINGS
            .iter()
            .find(|(r, _)| *r == filter.rating)
            .map_or_else(|| t("Any rating"), |(_, name)| t(name));
        combo(ui, id.with("rating"), rating, |ui| {
            for (option, name) in RATINGS {
                ui.selectable_value(&mut filter.rating, option, t(name));
            }
        });
        combo(
            ui,
            id.with("order"),
            &tf(format!("Sort: {}", t(filter.order.label()))),
            |ui| {
                for (option, name) in Order::ALL {
                    ui.selectable_value(&mut filter.order, option, t(name));
                }
            },
        );
        if (filter.mine || hits.iter().any(|h| h.mine))
            && theme::control_pill(ui, t("In my library"), filter.mine).clicked()
        {
            filter.mine = !filter.mine;
        }
        if filter.narrowed()
            && theme::control_pill(ui, &icons::with_label(Icon::X, t("Clear filters")), false)
                .clicked()
        {
            *filter = filter.cleared();
        }
    });
}

fn combo(ui: &mut Ui, id: egui::Id, shown: &str, options: impl FnOnce(&mut Ui)) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(RichText::new(shown).size(14.0))
        .height(420.0)
        .show_ui(ui, options);
}

/// Said when the filters leave nothing of what was found. Clears them on a click.
pub fn nothing_fits(ui: &mut Ui, filter: &mut Filter) {
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        ui.label(icons::sized(Icon::ListFilter, 40.0).color(theme::muted()));
        ui.add_space(6.0);
        ui.label(RichText::new(t("Nothing fits these filters")).size(18.0));
        ui.add_space(12.0);
        if theme::secondary_button(ui, t("Clear filters")).clicked() {
            *filter = Filter {
                order: filter.order,
                ..Filter::default()
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, kind: TitleKind, year: u16, rating: u8, genres: &[&'static str]) -> Hit {
        Hit {
            card: TitleCard {
                id: id.to_owned(),
                name: id.to_owned(),
                kind,
                year: Some(year),
                rating: Some(rating),
                genres: genres.to_vec(),
                ..TitleCard::default()
            },
            mine: id == "a",
        }
    }

    fn sample() -> Vec<Hit> {
        vec![
            hit("a", TitleKind::Series, 2001, 70, &["Drama"]),
            hit("b", TitleKind::Movie, 2015, 60, &["Horror", "Drama"]),
            hit("c", TitleKind::Series, 2010, 85, &["Comedy"]),
            hit("d", TitleKind::Movie, 1955, 79, &[]),
        ]
    }

    fn ids(filter: Filter) -> String {
        filter
            .apply(&sample())
            .iter()
            .map(|h| h.card.id.as_str())
            .collect()
    }

    #[test]
    fn filters_combine() {
        let any = Filter::default();
        assert_eq!(ids(any), "abcd");
        let series = Filter {
            what: What::Series,
            ..any
        };
        assert_eq!(ids(series), "ac");
        let drama = Filter {
            genre: Some("Drama"),
            ..any
        };
        assert_eq!(ids(drama), "ab");
        assert_eq!(
            ids(Filter {
                what: What::Movies,
                ..drama
            }),
            "b"
        );
        assert_eq!(
            ids(Filter {
                years: Years::Decade(2010),
                ..any
            }),
            "bc"
        );
        assert_eq!(
            ids(Filter {
                years: Years::Older,
                ..any
            }),
            "d"
        );
        assert_eq!(ids(Filter { rating: 70, ..any }), "acd");
        assert_eq!(ids(Filter { mine: true, ..any }), "a");
        assert_eq!(
            ids(Filter {
                what: What::Live,
                ..any
            }),
            ""
        );
    }

    #[test]
    fn orders_what_is_left() {
        let by = |order| {
            ids(Filter {
                order,
                ..Filter::default()
            })
        };
        assert_eq!(by(Order::Newest), "bcad");
        assert_eq!(by(Order::TopRated), "cdab");
        assert_eq!(by(Order::Name), "abcd");
    }

    #[test]
    fn offers_only_what_is_there() {
        let (genres, years) = choices(&sample(), What::All);
        assert_eq!(genres, [("Drama", 2), ("Comedy", 1), ("Horror", 1)]);
        assert_eq!(
            years,
            [Years::Decade(2010), Years::Decade(2000), Years::Older]
        );
        let (genres, _) = choices(&sample(), What::Series);
        assert_eq!(genres, [("Comedy", 1), ("Drama", 1)]);
    }

    #[test]
    fn clearing_keeps_the_kind_and_order() {
        let filter = Filter {
            what: What::Series,
            genre: Some("Drama"),
            mine: true,
            order: Order::Newest,
            ..Filter::default()
        };
        assert!(filter.narrowed());
        let cleared = filter.cleared();
        assert!(!cleared.narrowed());
        assert_eq!((cleared.what, cleared.order), (What::Series, Order::Newest));
    }
}
