//! Understanding a title search: what the words ask for ("90s horror movies",
//! "dune 2021"), and how well each title answers it. No network, no state.

use crate::discovery::TitleCard;
use crate::genres::Genre;
use crate::library::TitleKind;

/// What a search asks for, beside its words as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// The words as typed, in plain letters.
    pub typed: String,
    /// The words left once the hints below are taken out.
    pub text: String,
    /// Films or series, from words like "movies" and "show".
    pub kind: Option<TitleKind>,
    /// First and last year, from `2021`, `2010-2015` or `90s`.
    pub years: Option<(u16, u16)>,
    /// A genre, when it is all that is left.
    pub genre: Option<&'static Genre>,
}

impl Ask {
    /// Reads a search. `this_year` bounds what counts as a year.
    #[must_use]
    pub fn read(query: &str, this_year: u16) -> Self {
        let mut ask = Self {
            typed: plain_words(query).join(" "),
            ..Self::default()
        };
        let mut left = Vec::new();
        for word in query.split_whitespace() {
            let bare = word
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            if let Some(years) = years_in(&bare, this_year) {
                ask.years = Some(years);
            } else if let Some(kind) = kind_word(&bare) {
                ask.kind = Some(kind);
            } else {
                left.push(word);
            }
        }
        let left = left.join(" ");
        ask.genre = crate::genres::named(&left);
        if ask.genre.is_none() {
            ask.text = plain_words(&left).join(" ");
        }
        ask
    }

    /// Words were taken out as hints, so `text` differs from what was typed.
    #[must_use]
    pub const fn has_hints(&self) -> bool {
        self.kind.is_some() || self.years.is_some() || self.genre.is_some()
    }

    /// Only hints, no name: a list to browse, like "horror movies".
    #[must_use]
    pub const fn browses(&self) -> bool {
        self.text.is_empty() && self.has_hints()
    }

    /// How well `card` answers, higher is better; `None` when neither its name
    /// nor the hints fit. `owned` titles come before equals.
    #[must_use]
    pub fn score(&self, card: &TitleCard, owned: bool) -> Option<u32> {
        let typed = name_score(&self.typed, &card.name);
        let name = if self.text.is_empty() || self.text == self.typed {
            typed
        } else {
            // Slightly behind a title named exactly as typed ("Scary Movie").
            typed.max(name_score(&self.text, &card.name).saturating_sub(20))
        };
        let year = match (self.years, card.year) {
            (Some((from, to)), Some(year)) if (from..=to).contains(&year) => 200,
            // Sources disagree by a year about when something came out.
            (Some((from, to)), Some(year))
                if from == to && year.abs_diff(from) == 1 && !self.browses() =>
            {
                100
            }
            _ => 0,
        };
        let kind = self.kind.is_none_or(|k| k == card.kind);
        let genre = self.genre.is_none_or(|g| card.genres.contains(&g.name));
        let hints_fit = self.browses() && (self.years.is_none() || year > 0) && kind && genre;
        if name == 0 && !hints_fit {
            return None;
        }
        let mut score = name + year;
        if self.kind.is_some() && kind {
            score += 100;
        }
        if self.genre.is_some() && genre {
            score += 50;
        }
        if owned {
            score += 90;
        }
        Some(score + known(card.popularity))
    }
}

/// Up to 120 points for how well known a title is, evening out the extremes.
fn known(popularity: u32) -> u32 {
    (popularity.saturating_add(1).ilog2() * 14).min(120)
}

/// Films or series, for a word that says so.
fn kind_word(word: &str) -> Option<TitleKind> {
    match word {
        "movie" | "movies" | "film" | "films" => Some(TitleKind::Movie),
        "series" | "show" | "shows" | "tv" => Some(TitleKind::Series),
        _ => None,
    }
}

/// `2021`, `2010-2015`, `90s` or `1990s` as first and last year.
fn years_in(word: &str, this_year: u16) -> Option<(u16, u16)> {
    let year = |text: &str| -> Option<u16> {
        let year: u16 = (text.len() == 4).then(|| text.parse().ok())??;
        (1900..=this_year.saturating_add(1))
            .contains(&year)
            .then_some(year)
    };
    if let Some((from, to)) = word.split_once(['-', '–']) {
        let (from, to) = (year(from)?, year(to)?);
        return (from <= to).then_some((from, to));
    }
    if let Some(decade) = word.strip_suffix('s') {
        let first = match decade.len() {
            4 => year(decade)?,
            2 => {
                let short: u16 = decade.parse().ok()?;
                // "20s" is this century, "30s" to "90s" the last.
                if short <= this_year % 100 {
                    2000 + short
                } else {
                    1900 + short
                }
            }
            _ => return None,
        };
        return (first % 10 == 0).then_some((first, first + 9));
    }
    year(word).map(|y| (y, y))
}

/// Lower-case words in plain letters: "Amélie" is `amelie`, "Schindler's" is
/// `schindlers`, and `&` is "and".
#[must_use]
pub fn plain_words(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\'' | '\u{2019}' | '`' => {}
            '&' => plain.push_str(" and "),
            _ => plain.extend(c.to_lowercase().map(unaccented)),
        }
    }
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A lower-case Latin letter without its accent.
const fn unaccented(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' | 'ș' => 's',
        'ť' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// How well `query` (plain words) matches a title's `name`: 1000 for the same
/// name down to 350 for one with a typo, 0 when a word matches nothing.
#[must_use]
pub fn name_score(query: &str, name: &str) -> u32 {
    let wanted = plain_words(query);
    let have = plain_words(name);
    if wanted.is_empty() || have.is_empty() {
        return 0;
    }
    // "spiderman" is "Spider-Man".
    if wanted.concat() == have.concat() {
        return 1000;
    }
    let after_article = |words: &[String]| -> Vec<String> {
        let skip = usize::from(
            words.len() > 1
                && words
                    .first()
                    .is_some_and(|w| matches!(w.as_str(), "the" | "a" | "an")),
        );
        words.iter().skip(skip).cloned().collect()
    };
    let (short, title) = (after_article(&wanted), after_article(&have));
    if short == title {
        return 980;
    }
    if title.starts_with(&short) {
        return 800;
    }
    if title.windows(short.len()).any(|w| w == short) {
        return 650;
    }
    let mut sum = 0;
    for word in &wanted {
        let best = have.iter().map(|h| word_score(word, h)).max().unwrap_or(0);
        if best == 0 {
            return 0;
        }
        sum += best;
    }
    let average = sum / u32::try_from(wanted.len()).unwrap_or(u32::MAX);
    300 + average * 50
}

/// 4 for the same word, 3 for its start, 2 for a part, 1 for a typo, else 0.
fn word_score(word: &str, have: &str) -> u32 {
    let len = word.chars().count();
    if have == word {
        return 4;
    }
    if have.starts_with(word) {
        return 3;
    }
    if len >= 4 && have.contains(word) {
        return 2;
    }
    let allowed = match len {
        0..=3 => return 0,
        4..=7 => 1,
        _ => 2,
    };
    // A typo in a word, or in the part typed so far.
    let start: String = have.chars().take(len).collect();
    u32::from(edit_distance(word, have) <= allowed || edit_distance(word, &start) <= allowed)
}

/// Edits (insertions, deletions, substitutions) between two words.
#[must_use]
pub fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if ca == *cb {
                diagonal
            } else {
                1 + diagonal.min(above).min(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

/// What to ask a catalog that knows no typos after it found nothing: the longest
/// word cut to its first two thirds, where a typo is less likely. `None` when no
/// word is long enough to cut.
#[must_use]
pub fn looser(text: &str) -> Option<String> {
    let mut words = plain_words(text);
    let longest = words.iter_mut().max_by_key(|w| w.chars().count())?;
    let len = longest.chars().count();
    if len < 5 {
        return None;
    }
    *longest = longest.chars().take(len * 2 / 3).collect();
    Some(words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, kind: TitleKind, year: u16, popularity: u32) -> TitleCard {
        TitleCard {
            name: name.to_owned(),
            kind,
            year: Some(year),
            popularity,
            ..TitleCard::default()
        }
    }

    fn best<'a>(query: &str, cards: &'a [TitleCard]) -> Option<(&'a str, Option<u16>)> {
        let ask = Ask::read(query, 2026);
        cards
            .iter()
            .filter_map(|c| Some((ask.score(c, false)?, c)))
            .max_by_key(|(score, _)| *score)
            .map(|(_, c)| (c.name.as_str(), c.year))
    }

    #[test]
    fn reads_years_kinds_and_genres_out_of_a_search() {
        let ask = Ask::read("Dune 2021", 2026);
        assert_eq!((ask.text.as_str(), ask.years), ("dune", Some((2021, 2021))));
        assert!(!ask.browses());
        let ask = Ask::read("90s horror movies", 2026);
        assert_eq!(ask.genre.map(|g| g.name), Some("Horror"));
        assert_eq!(ask.kind, Some(TitleKind::Movie));
        assert_eq!(ask.years, Some((1990, 1999)));
        assert!(ask.browses());
        assert_eq!(
            Ask::read("comedy 2010-2015", 2026).years,
            Some((2010, 2015))
        );
        assert_eq!(Ask::read("20s", 2026).years, Some((2020, 2029)));
        // Not a year, not a hint.
        let ask = Ask::read("blade runner 2049", 2026);
        assert_eq!(ask.years, None);
        assert_eq!(ask.text, "blade runner 2049");
        assert!(!ask.has_hints());
        assert_eq!(Ask::read("", 2026), Ask::default());
    }

    #[test]
    fn the_year_picks_between_films_of_one_name() {
        let cards = [
            card("Dune", TitleKind::Movie, 1984, 40),
            card("Dune", TitleKind::Movie, 2021, 300),
            card("Dune: Part Two", TitleKind::Movie, 2024, 400),
        ];
        assert_eq!(best("dune", &cards), Some(("Dune", Some(2021))));
        assert_eq!(best("dune 1984", &cards), Some(("Dune", Some(1984))));
        assert_eq!(best("dune part two", &cards).map(|b| b.1), Some(Some(2024)));
    }

    #[test]
    fn a_title_named_like_a_hint_still_wins() {
        let cards = [
            card("Scary Movie", TitleKind::Movie, 2000, 50),
            card("Scary Stories", TitleKind::Movie, 2019, 900),
            card("1917", TitleKind::Movie, 2019, 80),
            card("Silent Film", TitleKind::Movie, 1917, 900),
        ];
        assert_eq!(
            best("scary movie", &cards).map(|b| b.0),
            Some("Scary Movie")
        );
        assert_eq!(best("1917", &cards).map(|b| b.0), Some("1917"));
    }

    #[test]
    fn forgives_typos_accents_and_punctuation() {
        assert_eq!(name_score("amelie", "Amélie"), 1000);
        assert_eq!(name_score("spiderman", "Spider-Man"), 1000);
        assert_eq!(name_score("schindlers list", "Schindler's List"), 1000);
        assert_eq!(name_score("matrix", "The Matrix"), 980);
        assert!(name_score("breking bad", "Breaking Bad") > 300);
        assert!(name_score("intersteller", "Interstellar") > 300);
        assert_eq!(name_score("breking bad", "The Wire"), 0);
        // Short words must match, so "up" doesn't find everything.
        assert_eq!(name_score("up", "It"), 0);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn browsing_keeps_what_fits_every_hint() {
        let ask = Ask::read("90s horror movies", 2026);
        let mut scream = card("Scream", TitleKind::Movie, 1996, 90);
        assert_eq!(ask.score(&scream, false), None, "not known to be horror");
        scream.genres = vec!["Horror"];
        assert!(ask.score(&scream, false).is_some());
        scream.year = Some(2022);
        assert_eq!(ask.score(&scream, false), None);
    }

    #[test]
    fn your_own_copy_comes_before_an_equal() {
        let ask = Ask::read("dune", 2026);
        let dune = card("Dune", TitleKind::Movie, 1984, 0);
        assert!(ask.score(&dune, true) > ask.score(&dune, false));
    }

    #[test]
    fn loosens_the_longest_word() {
        assert_eq!(looser("intersteller").as_deref(), Some("interste"));
        assert_eq!(looser("the wtcher").as_deref(), Some("the wtch"));
        assert_eq!(looser("up"), None);
    }
}
