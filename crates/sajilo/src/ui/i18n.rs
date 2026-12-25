//! The interface in the viewer's language.
//!
//! The English text is the key: `t("Play")` gives the text for it in the
//! language chosen, or the same English when there is none yet. Each language
//! is a file of `English<Tab>translation` lines in `assets/lang`, so one can
//! be added or corrected without touching code.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// A language the interface can be shown in.
struct Language {
    /// Its code, as kept in the settings.
    code: &'static str,
    /// Its own name.
    name: &'static str,
    texts: LazyLock<HashMap<&'static str, &'static str>>,
    /// The texts with `{}` in them, those with the most words first.
    sentences: LazyLock<Vec<(&'static str, &'static str)>>,
}

const NEPALI: &str = include_str!("../../assets/lang/ne.tsv");

/// The languages besides English, which needs no file.
static OTHERS: [Language; 1] = [Language {
    code: "ne",
    name: "नेपाली",
    texts: LazyLock::new(|| read(NEPALI)),
    sentences: LazyLock::new(|| sentences(NEPALI)),
}];

/// Which language shows: 0 for English, else one more than its place in
/// [`OTHERS`].
static CHOSEN: AtomicU8 = AtomicU8::new(0);

/// Codes and names of the languages to choose from, English first.
pub fn languages() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once(("en", "English")).chain(OTHERS.iter().map(|l| (l.code, l.name)))
}

/// Shows the interface in the language `code`; English for one that isn't here.
pub fn choose(code: &str) {
    let place = OTHERS
        .iter()
        .zip(1u8..)
        .find_map(|(l, n)| (l.code == code).then_some(n))
        .unwrap_or(0);
    CHOSEN.store(place, Ordering::Relaxed);
}

/// `english` in the language chosen.
pub fn t(english: &str) -> &str {
    chosen()
        .and_then(|language| language.texts.get(english).copied())
        .unwrap_or(english)
}

/// A finished sentence with numbers or names in it, such as `Season 2`, in the
/// language chosen. The language file has it as `Season {}`; there `{}` stands
/// for the next name or number, or `{2}` for the second when the order differs.
pub fn tf(english: String) -> String {
    let Some(language) = chosen() else {
        return english;
    };
    language
        .sentences
        .iter()
        .find_map(|(pattern, translated)| Some(fill(translated, &blanks(pattern, &english)?)))
        .unwrap_or(english)
}

fn chosen() -> Option<&'static Language> {
    let place = usize::from(CHOSEN.load(Ordering::Relaxed)).checked_sub(1)?;
    OTHERS.get(place)
}

/// What stands in place of each `{}` of `pattern` in `text`, if it fits.
fn blanks<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = pattern.split("{}");
    let mut rest = text.strip_prefix(parts.next()?)?;
    let mut parts: Vec<&str> = parts.collect();
    let last = parts.pop()?;
    let mut found = Vec::with_capacity(parts.len() + 1);
    for part in parts {
        let (blank, after) = rest.split_once(part)?;
        found.push(blank);
        rest = after;
    }
    found.push(rest.strip_suffix(last)?);
    Some(found)
}

/// Puts `blanks`, each translated if it can be, into `translated`.
fn fill(translated: &str, blanks: &[&str]) -> String {
    let mut out = String::with_capacity(translated.len() + 16);
    let mut next = 0;
    let mut rest = translated;
    while let Some((before, (place, after))) = rest
        .split_once('{')
        .and_then(|(before, r)| Some((before, r.split_once('}')?)))
    {
        let at = place.parse::<usize>().map_or(next, |n| n.saturating_sub(1));
        next += 1;
        out.push_str(before);
        out.push_str(blanks.get(at).map_or("", |blank| t(blank)));
        rest = after;
    }
    out.push_str(rest);
    out
}

fn sentences(file: &'static str) -> Vec<(&'static str, &'static str)> {
    let mut found: Vec<_> = file
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(english, _)| english.contains("{}"))
        .collect();
    found.sort_by_key(|(english, _)| std::cmp::Reverse(english.replace("{}", "").len()));
    found
}

fn read(file: &'static str) -> HashMap<&'static str, &'static str> {
    file.lines()
        .filter_map(|line| line.split_once('\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_every_language_can_be_read() {
        for language in &OTHERS {
            assert_eq!(language.texts.len(), NEPALI.lines().count());
            assert!(
                language
                    .texts
                    .iter()
                    .all(|(k, v)| !k.is_empty() && !v.trim().is_empty())
            );
        }
    }

    #[test]
    fn what_has_no_translation_stays_english() {
        let nepali = &OTHERS[0].texts;
        assert_eq!(nepali.get("Play"), Some(&"चलाउनुहोस्"));
        assert_eq!(nepali.get("zebra"), None);
        assert_eq!(t("zebra"), "zebra");
    }

    #[test]
    fn sentences_keep_their_names_and_numbers() {
        let say = |english: &str| {
            OTHERS[0]
                .sentences
                .iter()
                .find_map(|(pattern, translated)| {
                    Some(fill(translated, &blanks(pattern, english)?))
                })
        };
        assert_eq!(say("Season 2").as_deref(), Some("सिजन 2"));
        assert_eq!(say("3 of 10 watched").as_deref(), Some("10 मध्ये 3 हेरियो"));
        assert_eq!(say("1 h 5 min").as_deref(), Some("1 घण्टा 5 मिनेट"));
        assert_eq!(say("Zebra"), None);
        assert_eq!(tf("Season 2".to_owned()), "Season 2");
    }

    #[test]
    fn every_sentence_uses_each_name_or_number() {
        for (english, translated) in OTHERS[0].sentences.iter() {
            let blanks = english.matches("{}").count();
            assert_eq!(translated.matches('{').count(), blanks, "{english}");
            let marks: Vec<String> = (0..blanks).map(|n| format!("<{n}>")).collect();
            let marks: Vec<&str> = marks.iter().map(String::as_str).collect();
            let filled = fill(translated, &marks);
            assert!(marks.iter().all(|mark| filled.contains(mark)), "{english}");
        }
    }

    #[test]
    fn languages_name_themselves() {
        let names: Vec<_> = languages().collect();
        assert_eq!(names, [("en", "English"), ("ne", "नेपाली")]);
    }
}
