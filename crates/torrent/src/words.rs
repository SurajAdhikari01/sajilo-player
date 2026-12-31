//! Learning a language from subtitles: the words of a line, what they mean,
//! and the ones the viewer keeps.
//!
//! Meanings come from the English Wiktionary, which is free and needs no key,
//! and from the viewer's own translation service when one is set up. Only the
//! word (and, for the service, its line) is sent, and only when clicked.

use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transcribe::{Translator, translate};

/// A dictionary that takes longer is not worth waiting for mid-film.
const PATIENCE: Duration = Duration::from_secs(12);
/// Meanings shown for a word.
const MEANINGS: usize = 4;
/// Where words are looked up.
const DICTIONARY: &str = "https://en.wiktionary.org/api/rest_v1/page/definition/";

/// A word the viewer kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWord {
    /// As it stood in the subtitles.
    pub word: String,
    /// What it means.
    pub meaning: String,
    /// The line it was in.
    pub line: String,
    /// The line, translated; empty without a translation service.
    pub line_meaning: String,
    /// The film or series it is from.
    pub title: String,
    /// When it was kept (unix seconds).
    pub at: u64,
}

/// A word being looked up, or what was found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Lookup {
    /// The word clicked.
    pub word: String,
    /// The line it is in.
    pub line: String,
    /// Still asking.
    pub busy: bool,
    /// What it means, one meaning each.
    pub meanings: Vec<String>,
    /// The line, translated.
    pub line_meaning: Option<String>,
    /// Why there is nothing to show.
    pub problem: Option<String>,
}

/// A run of text in a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece<'a> {
    /// The text.
    pub text: &'a str,
    /// A word, rather than spaces and signs.
    pub word: bool,
}

/// Splits `line` into words and what stands between them. Chinese characters
/// stand alone, as nothing separates them.
#[must_use]
pub fn pieces(line: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut kind = Kind::Between;
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        let next = chars.get(i + 1).map(|(_, c)| *c);
        // An apostrophe or hyphen inside a word belongs to it.
        let joins = matches!(c, '\'' | '’' | '-')
            && kind == Kind::Word
            && next.is_some_and(|n| Kind::of(n) == Kind::Word);
        let this = if joins { Kind::Word } else { Kind::of(c) };
        if at > start && (this != kind || this == Kind::Alone) {
            out.push(Piece {
                text: &line[start..at],
                word: kind != Kind::Between,
            });
            start = at;
        }
        kind = this;
    }
    if start < line.len() {
        out.push(Piece {
            text: &line[start..],
            word: kind != Kind::Between,
        });
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Between,
    Word,
    Alone,
}

impl Kind {
    fn of(c: char) -> Self {
        match c {
            '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' => Self::Alone,
            // Vowel signs of Devanagari and its relatives, and joined accents,
            // are marks, not letters.
            '\u{0300}'..='\u{036F}' | '\u{0900}'..='\u{0DFF}' | '\u{0E00}'..='\u{0E7F}'
                if !matches!(c, '\u{0964}' | '\u{0965}') =>
            {
                Self::Word
            }
            c if c.is_alphanumeric() => Self::Word,
            _ => Self::Between,
        }
    }
}

/// What was found for a word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Its meanings.
    pub meanings: Vec<String>,
    /// Its line, translated.
    pub line_meaning: Option<String>,
}

/// Looks up `word`, spoken in `language` (any code, may be empty), and
/// translates it and its `line` when `translator` is set up.
///
/// # Errors
/// Fails when neither the dictionary nor the service has an answer.
pub async fn look_up(
    word: &str,
    line: &str,
    language: &str,
    translator: &Translator,
) -> anyhow::Result<Found> {
    let (known, translated) = tokio::join!(define(word, language), async {
        if translator.ready() {
            Some(translate(translator, &[word.to_owned(), line.replace('\n', " ")]).await)
        } else {
            None
        }
    });
    let mut found = Found::default();
    let mut problem = None;
    match translated {
        Some(Ok(both)) => {
            let mut both = both.into_iter();
            found
                .meanings
                .extend(both.next().filter(|m| !m.trim().is_empty()));
            found.line_meaning = both.next().filter(|m| !m.trim().is_empty());
        }
        Some(Err(e)) => problem = Some(e),
        None => {}
    }
    match known {
        Ok(meanings) => found.meanings.extend(meanings),
        Err(e) => {
            problem.get_or_insert(e);
        }
    }
    if found.meanings.is_empty() && found.line_meaning.is_none() {
        return Err(problem.unwrap_or_else(|| anyhow::anyhow!("not in the dictionary")));
    }
    Ok(found)
}

/// Meanings of `word` from Wiktionary, trying it as written and in small
/// letters (a line starts with a capital).
async fn define(word: &str, language: &str) -> anyhow::Result<Vec<String>> {
    let client = reqwest::Client::builder()
        .user_agent(crate::metadata::USER_AGENT)
        .timeout(PATIENCE)
        .build()?;
    let small = word.to_lowercase();
    let mut asked = vec![small.as_str()];
    if small != word {
        asked.push(word);
    }
    for form in asked {
        let mut address = reqwest::Url::parse(DICTIONARY)?;
        address
            .path_segments_mut()
            .map_err(|()| anyhow::anyhow!("a bad address"))?
            .pop_if_empty()
            .push(form);
        let answer = client
            .get(address)
            .send()
            .await
            .context("contacting the dictionary")?;
        if answer.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        let body: Value = answer.error_for_status()?.json().await?;
        let found = meanings(&body, language);
        if !found.is_empty() {
            return Ok(found);
        }
    }
    anyhow::bail!("not in the dictionary")
}

/// The first meanings in a Wiktionary answer, for `language` when it has it.
fn meanings(body: &Value, language: &str) -> Vec<String> {
    let Some(sections) = body.as_object() else {
        return Vec::new();
    };
    let wanted = crate::player::language_key(language);
    let entries = sections
        .iter()
        .find(|(code, _)| {
            !wanted.is_empty() && crate::player::language_key(code.as_str()) == wanted
        })
        // Without a language, English comes last: the viewer reads it already.
        .or_else(|| {
            sections
                .iter()
                .find(|(code, _)| !matches!(code.as_str(), "en" | "other"))
        })
        .or_else(|| sections.iter().find(|(code, _)| *code == "en"))
        .or_else(|| sections.iter().next())
        .and_then(|(_, entries)| entries.as_array());
    entries
        .into_iter()
        .flatten()
        .flat_map(|entry| {
            let part = entry
                .get("partOfSpeech")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_lowercase();
            entry
                .get("definitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.get("definition").and_then(Value::as_str))
                .map(plain)
                .filter(|text| !text.is_empty())
                .map(move |text| {
                    if part.is_empty() {
                        text
                    } else {
                        format!("({part}) {text}")
                    }
                })
        })
        .take(MEANINGS)
        .collect()
}

/// `html` without its tags, on one line.
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words as a tab-separated file, which Anki imports as cards: the word,
/// its meaning, the line, the line translated, and where it is from.
#[must_use]
pub fn cards(words: &[SavedWord]) -> String {
    let clean = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::from("#separator:tab\n#html:false\n");
    for word in words {
        let row = [
            &word.word,
            &word.meaning,
            &word.line,
            &word.line_meaning,
            &word.title,
        ]
        .map(|field| clean(field));
        out.push_str(&row.join("\t"));
        out.push('\n');
    }
    out
}

/// Follows the subtitles, to stop after each line and leave it standing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reader {
    /// The line that stands on screen.
    pub line: String,
    /// What the player said last, to notice when it moves on.
    said: String,
    position: f64,
    /// The player was asked to stop and hasn't yet.
    stopping: bool,
    stopped: bool,
}

impl Reader {
    /// Takes in what the player shows now. True when the player should stop,
    /// because a line just ended and `each_line` is on.
    pub fn follow(&mut self, said: &str, position: f64, paused: bool, each_line: bool) -> bool {
        let jumped = (position - self.position).abs() > 1.5;
        self.position = position;
        let moved_on = said != self.said;
        said.clone_into(&mut self.said);
        if paused || (self.stopping && !jumped) {
            if paused {
                self.stopping = false;
            }
            // A line that ended as the player stopped stays; a seek shows the
            // line at the new place.
            if !self.stopped || jumped {
                self.stopped = paused;
                if jumped {
                    said.clone_into(&mut self.line);
                }
            }
            return false;
        }
        let going_on = std::mem::take(&mut self.stopped);
        self.stopping = false;
        if each_line && moved_on && !going_on && !jumped && !self.line.is_empty() {
            self.stopping = true;
            return true;
        }
        said.clone_into(&mut self.line);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn words(line: &str) -> Vec<&str> {
        pieces(line)
            .into_iter()
            .filter(|p| p.word)
            .map(|p| p.text)
            .collect()
    }

    #[test]
    fn a_line_splits_into_its_words() {
        assert_eq!(
            words("¿Qué tal, l'ami? - It's half-done."),
            ["Qué", "tal", "l'ami", "It's", "half-done"]
        );
        assert_eq!(words("तिमी कहाँ छौ।"), ["तिमी", "कहाँ", "छौ"]);
        assert_eq!(words("你好 OK"), ["你", "好", "OK"]);
        assert_eq!(words("..."), Vec::<&str>::new());
    }

    #[test]
    fn nothing_of_a_line_is_lost() {
        for line in ["", " - ¡Hola! ", "'quoted' word's", "你好,世界"] {
            let joined: String = pieces(line).iter().map(|p| p.text).collect();
            assert_eq!(joined, line);
        }
    }

    #[test]
    fn meanings_are_read_for_the_spoken_language() {
        let entry =
            |text: &str| json!([{"partOfSpeech": "Noun", "definitions": [{"definition": text}]}]);
        let body = json!({
            "en": entry("an English word"),
            "es": entry("<a href=\"x\">dog</a> &amp; <b>friend</b>"),
            "other": entry("something else"),
        });
        assert_eq!(meanings(&body, "spa"), ["(noun) dog & friend"]);
        assert_eq!(meanings(&body, "en"), ["(noun) an English word"]);
        assert_eq!(meanings(&body, ""), ["(noun) dog & friend"]);
        assert_eq!(meanings(&json!({}), "es"), Vec::<String>::new());
    }

    #[test]
    fn kept_words_make_cards_with_one_row_each() {
        let word = SavedWord {
            word: "perro".to_owned(),
            meaning: "dog".to_owned(),
            line: "El\tperro\nladra".to_owned(),
            title: "Film".to_owned(),
            ..SavedWord::default()
        };
        assert_eq!(
            cards(&[word]),
            "#separator:tab\n#html:false\nperro\tdog\tEl perro ladra\t\tFilm\n"
        );
    }

    #[test]
    fn the_player_stops_after_a_line_which_stays() {
        let mut reader = Reader::default();
        assert!(!reader.follow("", 1.0, false, true));
        assert!(!reader.follow("one", 1.1, false, true));
        // The next line follows at once: stop, and keep showing the first.
        assert!(reader.follow("two", 1.2, false, true));
        assert_eq!(reader.line, "one");
        // The player needs a moment to stop; it is asked only once.
        assert!(!reader.follow("two", 1.25, false, true));
        assert!(!reader.follow("two", 1.25, true, true));
        assert_eq!(reader.line, "one");
        // Going on shows the next line without stopping again.
        assert!(!reader.follow("two", 1.3, false, true));
        assert_eq!(reader.line, "two");
        assert!(reader.follow("", 2.0, false, true));
    }

    #[test]
    fn a_jump_or_the_switch_off_never_stops_the_player() {
        let mut reader = Reader::default();
        assert!(!reader.follow("one", 0.1, false, true));
        assert!(!reader.follow("two", 60.0, false, true));
        assert_eq!(reader.line, "two");
        assert!(!reader.follow("three", 60.1, false, false));
        assert_eq!(reader.line, "three");
        // Paused, then moved somewhere else.
        assert!(!reader.follow("three", 60.2, true, true));
        assert!(!reader.follow("four", 90.0, true, true));
        assert_eq!(reader.line, "four");
    }
}
