//! Which languages a film or episode can be heard in: from the tracks of the
//! copy on this computer, and from the names of the versions found online.

use crate::library::Title;
use crate::player::language_key;
use crate::streams::{Candidate, release_languages};

/// A language to play a video in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOption {
    /// Its two-letter code.
    pub code: String,
    /// The language it was made in.
    pub original: bool,
    /// The copy on this computer has it.
    pub here: bool,
    /// Versions found that have it.
    pub versions: usize,
    /// Versions with several languages that don't say which.
    pub maybe: usize,
}

/// How likely a version is to have a language, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// It says so, or it is the original language of an untagged version.
    Yes,
    /// Several languages, not named.
    Maybe,
    /// Another language.
    No,
}

/// Whether a version tagged `tags` can be heard in `code`. An untagged one is in
/// the original language, and one with several has the original among them.
#[must_use]
pub fn fit(tags: &[String], code: &str, original: Option<&str>) -> Fit {
    let multi = tags.iter().any(|t| t == "multi");
    let is_original = original.is_some_and(|o| language_key(o) == code);
    if tags.iter().any(|t| t == code) || (is_original && (multi || tags.is_empty())) {
        Fit::Yes
    } else if multi || (tags.is_empty() && original.is_none()) {
        Fit::Maybe
    } else {
        Fit::No
    }
}

/// [`fit`] for a version found online.
#[must_use]
pub fn candidate_fit(candidate: &Candidate, code: &str, original: Option<&str>) -> Fit {
    fit(
        &release_languages(&candidate.title, &candidate.detail),
        code,
        original,
    )
}

/// The languages to hear a title in when none was chosen for it: those in
/// Settings, and the one it was made in. None when that isn't known.
#[must_use]
pub fn unasked(usual: &str, original: Option<&str>) -> Vec<String> {
    let Some(original) = original.map(language_key).filter(|o| !o.is_empty()) else {
        return Vec::new();
    };
    let mut codes: Vec<String> = Vec::new();
    for code in usual.split(',').map(language_key).chain([original]) {
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// The languages to offer, the original first.
///
/// Then come those on this computer, then those most versions have. `here`
/// holds the copy's own tracks, and `usual` the viewer's language, offered once
/// a version may have it.
#[must_use]
pub fn options(
    original: Option<&str>,
    here: &[String],
    candidates: &[Candidate],
    usual: &str,
) -> Vec<AudioOption> {
    let original = original.map(language_key).filter(|o| !o.is_empty());
    let tags: Vec<Vec<String>> = candidates
        .iter()
        .filter(|c| !c.local && c.blocked.is_none())
        .map(|c| release_languages(&c.title, &c.detail))
        .collect();
    let multi = tags.iter().any(|t| t.iter().any(|l| l == "multi"));
    let mut codes: Vec<String> = Vec::new();
    let named = tags.iter().flatten().filter(|t| *t != "multi").cloned();
    let usual = usual
        .split(',')
        .map(language_key)
        .find(|l| !l.is_empty())
        .unwrap_or_else(|| "en".to_owned());
    for code in original
        .iter()
        .cloned()
        .chain(here.iter().cloned())
        .chain(named)
        .chain(multi.then_some(usual))
    {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    let mut options: Vec<AudioOption> = codes
        .into_iter()
        .map(|code| {
            let count = |wanted| {
                tags.iter()
                    .filter(|t| fit(t, &code, original.as_deref()) == wanted)
                    .count()
            };
            AudioOption {
                original: original.as_deref() == Some(&code),
                here: here.contains(&code),
                versions: count(Fit::Yes),
                maybe: count(Fit::Maybe),
                code,
            }
        })
        .collect();
    options.sort_by_key(|o| {
        (
            !o.original,
            !o.here,
            std::cmp::Reverse(o.versions),
            std::cmp::Reverse(o.maybe),
        )
    });
    options
}

/// The language chosen for `title`, as a two-letter code. `usual` is the audio
/// setting, which a "Dub" chosen in an older version stands for.
#[must_use]
pub fn chosen(title: &Title, usual: &str) -> Option<String> {
    title
        .preferred_audio_lang
        .clone()
        .or_else(|| title.anime_audio.map(|a| a.audio_languages(usual)))
        .and_then(|list| list.split(',').next().map(language_key))
        .filter(|code| !code.is_empty())
}

/// The language `title` was made in, when its details say.
#[must_use]
pub fn original(title: &Title) -> Option<&str> {
    title.metadata.as_ref()?.original_language.as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    #[test]
    fn a_title_is_heard_in_the_original_unless_asked() {
        assert_eq!(unasked("", Some("en")), ["en"]);
        assert_eq!(unasked("eng, es", Some("ja")), ["en", "es", "ja"]);
        assert_eq!(unasked("en", None), Vec::<String>::new());
    }

    #[test]
    fn untagged_and_mixed_versions_have_the_original() {
        assert_eq!(fit(&[], "ja", Some("ja")), Fit::Yes);
        assert_eq!(fit(&[], "en", Some("ja")), Fit::No);
        assert_eq!(fit(&tags(&["multi"]), "ja", Some("ja")), Fit::Yes);
        assert_eq!(fit(&tags(&["multi"]), "en", Some("ja")), Fit::Maybe);
        assert_eq!(fit(&tags(&["it"]), "ja", Some("ja")), Fit::No);
        assert_eq!(fit(&tags(&["en", "it"]), "it", Some("ja")), Fit::Yes);
        assert_eq!(fit(&[], "en", None), Fit::Maybe);
    }

    #[test]
    fn languages_start_with_the_original_then_what_is_here() {
        let found = options(Some("ja"), &tags(&["ja", "en"]), &[], "");
        let codes: Vec<&str> = found.iter().map(|o| o.code.as_str()).collect();
        assert_eq!(codes, ["ja", "en"]);
        assert!(found[0].original && found[0].here && !found[1].original);
        assert_eq!(options(None, &[], &[], ""), []);
    }

    #[test]
    fn an_older_sub_or_dub_choice_still_counts() {
        use crate::anime::AnimeAudio;
        let mut title = Title {
            anime_audio: Some(AnimeAudio::Sub),
            ..Title::default()
        };
        assert_eq!(chosen(&title, "").as_deref(), Some("ja"));
        title.anime_audio = Some(AnimeAudio::Dub);
        assert_eq!(chosen(&title, "spa").as_deref(), Some("es"));
        title.preferred_audio_lang = Some("fr".to_owned());
        assert_eq!(chosen(&title, "").as_deref(), Some("fr"));
        assert_eq!(chosen(&Title::default(), "en"), None);
    }
}
