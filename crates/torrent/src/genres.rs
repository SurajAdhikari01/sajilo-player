//! TMDB's genres, for genre pages and for searching by genre.

/// One genre: its name and TMDB's ids for it among films and series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Genre {
    /// Name as shown.
    pub name: &'static str,
    /// TMDB's id among films.
    pub movie: Option<u32>,
    /// TMDB's id among series.
    pub tv: Option<u32>,
    /// Other words people search for it by.
    aliases: &'static [&'static str],
}

const fn genre(
    name: &'static str,
    movie: Option<u32>,
    tv: Option<u32>,
    aliases: &'static [&'static str],
) -> Genre {
    Genre {
        name,
        movie,
        tv,
        aliases,
    }
}

/// Every genre, films' and series' merged (their ids are stable).
pub const ALL: &[Genre] = &[
    genre("Action", Some(28), Some(10759), &["action & adventure"]),
    genre("Adventure", Some(12), Some(10759), &[]),
    genre(
        "Animation",
        Some(16),
        Some(16),
        &["animated", "cartoon", "cartoons", "anime"],
    ),
    genre(
        "Comedy",
        Some(35),
        Some(35),
        &["comedies", "funny", "sitcom"],
    ),
    genre("Crime", Some(80), Some(80), &[]),
    genre(
        "Documentary",
        Some(99),
        Some(99),
        &["documentaries", "docs"],
    ),
    genre("Drama", Some(18), Some(18), &["dramas"]),
    genre("Family", Some(10751), Some(10751), &[]),
    genre("Fantasy", Some(14), Some(10765), &[]),
    genre("History", Some(36), None, &["historical"]),
    genre("Horror", Some(27), None, &["scary"]),
    genre("Kids", None, Some(10762), &["children", "kid"]),
    genre("Music", Some(10402), None, &["musical", "musicals"]),
    genre("Mystery", Some(9648), Some(9648), &[]),
    genre("Reality", None, Some(10764), &["reality tv"]),
    genre(
        "Romance",
        Some(10749),
        None,
        &["romantic", "romcom", "rom-com"],
    ),
    genre(
        "Science Fiction",
        Some(878),
        Some(10765),
        &["sci-fi", "scifi", "sci fi", "sf", "sci-fi & fantasy"],
    ),
    genre("Thriller", Some(53), None, &["thrillers", "suspense"]),
    genre("War", Some(10752), Some(10768), &["war & politics"]),
    genre("Western", Some(37), Some(37), &["westerns"]),
];

/// The names of TMDB's genre ids for a film or a series.
#[must_use]
pub fn from_ids(ids: &[u32], kind: crate::library::TitleKind) -> Vec<&'static str> {
    ALL.iter()
        .filter(|g| {
            let id = match kind {
                crate::library::TitleKind::Movie => g.movie,
                crate::library::TitleKind::Series => g.tv,
            };
            id.is_some_and(|id| ids.contains(&id))
        })
        .map(|g| g.name)
        .collect()
}

/// The genres that names from TMDB or an add-on stand for, each once.
#[must_use]
pub fn from_names(names: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    for genre in names.iter().filter_map(|n| named(n)) {
        if !found.contains(&genre.name) {
            found.push(genre.name);
        }
    }
    found
}

/// TMDB's discover path for a search made only of hints ("90s horror movies"),
/// or `None` when `media` has no such genre.
#[must_use]
pub fn browse_path(ask: &crate::search::Ask, media: &str, kids: bool) -> Option<String> {
    let mut path = match ask.genre {
        Some(genre) => discover_path(genre, media, kids)?,
        None if kids && media == "tv" => {
            "discover/tv?with_genres=10762&sort_by=popularity.desc".to_owned()
        }
        None if kids => "discover/movie?sort_by=popularity.desc&include_adult=false&vote_count.gte=50&certification_country=US&certification.lte=PG".to_owned(),
        None => format!(
            "discover/{media}?sort_by=popularity.desc&include_adult=false&vote_count.gte=50"
        ),
    };
    if let Some((from, to)) = ask.years {
        let date = if media == "movie" {
            "primary_release_date"
        } else {
            "first_air_date"
        };
        path = format!("{path}&{date}.gte={from}-01-01&{date}.lte={to}-12-31");
    }
    Some(path)
}

/// The genre `text` names, ignoring case: its name or one of its aliases.
#[must_use]
pub fn named(text: &str) -> Option<&'static Genre> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    ALL.iter()
        .find(|g| g.name.to_lowercase() == text || g.aliases.iter().any(|a| *a == text))
}

/// TMDB's discover path for a genre's popular films or series (`media` is
/// `movie` or `tv`); for a Kids profile, films are limited to kids' ratings.
#[must_use]
pub fn discover_path(genre: &Genre, media: &str, kids: bool) -> Option<String> {
    let id = if media == "movie" {
        genre.movie
    } else {
        genre.tv
    }?;
    let mut path = format!(
        "discover/{media}?with_genres={id}&sort_by=popularity.desc&include_adult=false&vote_count.gte=50"
    );
    if kids && media == "movie" {
        path.push_str("&certification_country=US&certification.lte=PG");
    }
    if kids && media == "tv" {
        path = format!("discover/tv?with_genres={id},10762&sort_by=popularity.desc");
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_genres_by_name_or_alias() {
        assert_eq!(named("comedy").map(|g| g.name), Some("Comedy"));
        assert_eq!(named(" Sci-Fi ").map(|g| g.name), Some("Science Fiction"));
        assert_eq!(named("romcom").map(|g| g.name), Some("Romance"));
        assert_eq!(named("breaking bad"), None);
        assert_eq!(named(""), None);
    }

    #[test]
    fn reads_genres_and_browses_by_hints() {
        use crate::library::TitleKind;
        assert_eq!(from_ids(&[27, 35], TitleKind::Movie), ["Comedy", "Horror"]);
        assert_eq!(
            from_ids(&[10759], TitleKind::Series),
            ["Action", "Adventure"]
        );
        assert_eq!(
            from_names(&["Sci-Fi & Fantasy".to_owned(), "Nonsense".to_owned()]),
            ["Science Fiction"]
        );
        let ask = crate::search::Ask::read("90s horror movies", 2026);
        let path = browse_path(&ask, "movie", false).unwrap_or_default();
        assert!(path.contains("with_genres=27"), "{path}");
        assert!(
            path.contains("primary_release_date.gte=1990-01-01"),
            "{path}"
        );
        assert!(
            path.contains("primary_release_date.lte=1999-12-31"),
            "{path}"
        );
        assert_eq!(
            browse_path(&ask, "tv", false),
            None,
            "no horror series on TMDB"
        );
    }

    #[test]
    fn builds_discover_paths() {
        let horror = named("horror");
        assert!(horror.and_then(|g| discover_path(g, "tv", false)).is_none());
        let comedy = named("comedy");
        let films = comedy.and_then(|g| discover_path(g, "movie", true));
        assert!(films.is_some_and(|p| p.contains("with_genres=35") && p.contains("certification.lte=PG")));
    }
}
