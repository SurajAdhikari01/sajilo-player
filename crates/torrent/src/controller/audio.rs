//! The language a title is heard in: chosen on its page, it decides which
//! version plays and which of its tracks.

use std::path::PathBuf;
use std::time::Duration;

use crate::audio::{self, Fit};
use crate::engine::Engine;
use crate::library::{Location, Title};
use crate::player::{Track, TrackKind, language_key};
use crate::streams::Candidate;

use super::{CatalogReply, Controller, StreamRequest};

/// How long reading a file's tracks may take.
const PROBE_LIMIT: Duration = Duration::from_secs(20);

/// The languages a title is to be heard in.
struct Wanted {
    languages: Vec<String>,
    original: Option<String>,
}

impl Controller {
    /// Hears `title_id` in `language` from now on; `None` follows Settings.
    pub(super) fn set_title_audio(&mut self, title_id: &str, language: Option<&str>) {
        let open = self.detail.title.as_mut().filter(|t| t.id == title_id);
        for title in self.library.title_mut(title_id).into_iter().chain(open) {
            title.preferred_audio_lang = language.map(str::to_owned);
            title.anime_audio = None;
            // The choice replaces a track picked in the player.
            title.tracks.audio = None;
        }
        self.dirty = true;
        // Warmed up for the language before.
        self.clear_prewarms();
        self.remark_streams(title_id);
    }

    /// The language chosen for a title, else the usual ones and the original.
    fn audio_wanted(&self, title_id: &str) -> Option<Wanted> {
        let title = self.library.title(title_id).or_else(|| {
            let open = self.detail.title.as_ref();
            open.filter(|t| t.id == title_id)
        })?;
        let usual = &self.library.settings.audio_languages;
        let original = audio::original(title);
        let languages = audio::chosen(title, usual)
            .map_or_else(|| audio::unasked(usual, original), |chosen| vec![chosen]);
        (!languages.is_empty()).then(|| Wanted {
            languages,
            original: original.map(str::to_owned),
        })
    }

    /// Whether `candidate` can be heard in a language wanted for the title.
    fn audio_fit(
        &self,
        (title_id, video_key): (&str, &str),
        wanted: &Wanted,
        candidate: &Candidate,
    ) -> Fit {
        // The tracks of a copy here are known, whatever its name says.
        if candidate.local
            && let Some(here) = self.audio_here(title_id, video_key)
        {
            return if wanted.languages.iter().any(|l| here.contains(l)) {
                Fit::Yes
            } else {
                Fit::No
            };
        }
        wanted
            .languages
            .iter()
            .map(|l| audio::candidate_fit(candidate, l, wanted.original.as_deref()))
            .min()
            .unwrap_or(Fit::Maybe)
    }

    /// Puts the versions in the language wanted for the title first.
    pub(super) fn sort_by_audio(
        &self,
        title_id: &str,
        video_key: &str,
        candidates: &mut [Candidate],
    ) {
        if let Some(wanted) = self.audio_wanted(title_id) {
            candidates.sort_by_cached_key(|c| {
                (
                    c.blocked.is_some(),
                    self.audio_fit((title_id, video_key), &wanted, c),
                )
            });
        }
    }

    /// Leaves only the versions in the language wanted for the title. All of
    /// them when none is known, or, with `or_any`, when none has it.
    pub(super) fn in_chosen_audio(
        &self,
        title_id: &str,
        video_key: &str,
        candidates: Vec<Candidate>,
        or_any: bool,
    ) -> Vec<Candidate> {
        let Some(wanted) = self.audio_wanted(title_id) else {
            return candidates;
        };
        let fits = |c: &Candidate| {
            c.rejected.is_none()
                && c.blocked.is_none()
                && self.audio_fit((title_id, video_key), &wanted, c) != Fit::No
        };
        if or_any && !candidates.iter().any(fits) {
            return candidates;
        }
        candidates.into_iter().filter(|c| fits(c)).collect()
    }

    /// Whether a language was chosen for `title` on its page.
    pub(super) fn audio_asked(&self, title: &Title) -> bool {
        audio::chosen(title, &self.library.settings.audio_languages).is_some()
    }

    /// The versions to fetch an episode ahead from: in the language wanted,
    /// unless the viewer watches the series in another (`binge`).
    pub(super) fn ahead_in_audio(
        &self,
        title: &Title,
        video_key: &str,
        binge: Option<&crate::planner::Binge>,
        candidates: Vec<Candidate>,
    ) -> Vec<Candidate> {
        let original = audio::original(title);
        let usual = audio::unasked(&self.library.settings.audio_languages, original);
        let in_a_dub = !self.audio_asked(title)
            && binge.is_some_and(|binge| {
                usual
                    .iter()
                    .all(|l| audio::fit(&binge.languages, l, original) == Fit::No)
            });
        if in_a_dub {
            return candidates;
        }
        self.in_chosen_audio(&title.id, video_key, candidates, false)
    }

    /// The best version to play for `request`. Before the search is `done`, only
    /// one in the language chosen: a later answer may have it.
    pub(super) fn best_stream(&self, request: &StreamRequest, done: bool) -> Option<Candidate> {
        let (title, key) = (&request.title.id, &request.video_key);
        let fitting = self.in_chosen_audio(title, key, self.streams.candidates.clone(), done);
        crate::streams::best(&fitting).cloned()
    }

    /// The languages of the copy of a video on this computer, once read.
    fn audio_here(&self, title_id: &str, video_key: &str) -> Option<&Vec<String>> {
        self.audio_known
            .get(&(title_id.to_owned(), video_key.to_owned()))
    }

    /// The languages known for the videos of `title_id`, by video key.
    pub(super) fn audio_of(&self, title_id: &str) -> Vec<(String, Vec<String>)> {
        self.audio_known
            .iter()
            .filter(|((title, _), _)| title == title_id)
            .map(|((_, key), languages)| (key.clone(), languages.clone()))
            .collect()
    }

    /// Reads which languages the copy of a video on this computer has.
    pub(super) fn find_audio(&self, title_id: String, video_key: String) {
        if self.audio_here(&title_id, &video_key).is_some() {
            return;
        }
        let Some(path) = self.file_on_disk(&title_id, &video_key) else {
            return;
        };
        let Some(ffprobe) = crate::tools::find("ffprobe") else {
            return;
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let output = tokio::process::Command::from(crate::tools::quiet(ffprobe))
                .args(crate::home::media::ffprobe_args(&path.to_string_lossy()))
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output();
            let Ok(Ok(output)) = tokio::time::timeout(PROBE_LIMIT, output).await else {
                return;
            };
            let text = String::from_utf8_lossy(&output.stdout);
            let Some(probe) = crate::home::media::parse_probe(&text) else {
                return;
            };
            let languages = codes(probe.audio.iter().map(|t| t.language.as_str()));
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::Audio(title_id, video_key, languages))
                .await;
        });
    }

    /// The finished file of a video, if one is on this computer.
    fn file_on_disk(&self, title_id: &str, video_key: &str) -> Option<PathBuf> {
        let own = self
            .library
            .files
            .iter()
            .find(|f| f.title_id == title_id && f.key == video_key);
        if let Some(own) = own {
            return match own.location() {
                Location::Path(path) => Some(path),
                Location::Url(_) => None,
            };
        }
        self.library.downloads_of(title_id).find_map(|download| {
            let file = download.file_for(video_key)?;
            let handle = &self.loaded.get(&download.id)?.handle;
            let size = Engine::videos(handle)
                .ok()?
                .iter()
                .find(|v| v.file_id == file)?
                .len;
            let have = Engine::stats(handle).file_progress.get(file).copied()?;
            (size > 0 && have >= size)
                .then(|| Engine::file_path(handle, file))
                .flatten()
                .filter(|path| path.is_file())
        })
    }

    /// Keeps the languages of a copy, and ranks by them. Files that don't name
    /// their languages say nothing about the one chosen.
    pub(super) fn on_audio_read(&mut self, title: String, key: String, languages: Vec<String>) {
        if languages.is_empty() {
            return;
        }
        let known = (title, key);
        if self.audio_known.get(&known) != Some(&languages) {
            let title = known.0.clone();
            self.audio_known.insert(known, languages);
            self.remark_streams(&title);
        }
    }

    /// A track picked in the player is the title's language from then on, where
    /// one was chosen on its page.
    pub(super) fn follow_audio(title: &mut Title) {
        let picked = title.tracks.audio.as_ref().map(|t| language_key(&t.lang));
        if let Some(picked) = picked.filter(|p| !p.is_empty())
            && (title.preferred_audio_lang.is_some() || title.anime_audio.is_some())
        {
            title.preferred_audio_lang = Some(picked);
            title.anime_audio = None;
        }
    }
}

/// The two-letter codes of track languages, each once.
fn codes<'a>(tags: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for tag in tags {
        let code = language_key(tag);
        if !code.is_empty() && code != "und" && !found.contains(&code) {
            found.push(code);
        }
    }
    found
}

/// The languages of the audio among `tracks`.
pub(super) fn heard(tracks: &[Track]) -> Vec<String> {
    codes(
        tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| t.lang.as_str()),
    )
}

#[cfg(test)]
mod tests {
    use super::codes;
    use crate::controller::leave::tests::{controller, release, request};
    use crate::library::{Settings, Title};
    use crate::metadata::Metadata;
    use crate::player::language_tags;

    #[tokio::test]
    async fn the_original_language_plays_unless_asked() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut c = controller(dir.path()).await?;
        let title = Title {
            metadata: Some(Metadata {
                original_language: Some("en".to_owned()),
                ..Metadata::default()
            }),
            ..request().title
        };
        let id = title.id.clone();
        c.library.titles.push(title.clone());
        let mut dub = release("Dexter.Resurrection.S02E10.1080p.ColdFilm.mkv", 'a');
        dub.detail = "🇷🇺".to_owned();
        let original = release("Dexter Resurrection S02E10 1080p WEB-DL", 'b');
        let names = |found: Vec<crate::streams::Candidate>| -> Vec<String> {
            found.into_iter().map(|c| c.title).collect()
        };
        let both = vec![dub.clone(), original.clone()];
        let left = c.in_chosen_audio(&id, "movie", both.clone(), true);
        assert_eq!(names(left), [original.title.as_str()]);
        // Nothing else to play: the dub, once every answer is in.
        let left = c.in_chosen_audio(&id, "movie", vec![dub.clone()], true);
        assert_eq!(names(left), [dub.title.as_str()]);
        let none = c.in_chosen_audio(&id, "movie", vec![dub.clone()], false);
        assert_eq!(names(none), Vec::<String>::new());
        // A series watched in a dub goes on in it.
        let (ru, en) = (["ru".to_owned()], ["en".to_owned()]);
        let ahead = |tags: &[String]| {
            let binge = crate::planner::Binge {
                languages: tags.to_vec(),
                ..crate::planner::Binge::default()
            };
            names(c.ahead_in_audio(&title, "movie", Some(&binge), both.clone())).len()
        };
        assert_eq!((ahead(&ru), ahead(&en)), (2, 1));
        // Inside one file the original track is asked for too.
        assert_eq!(c.languages_for(Some(&title)).1, language_tags("en"));
        c.library.settings = Settings {
            audio_languages: "ru".to_owned(),
            ..c.library.settings.clone()
        };
        assert_eq!(c.languages_for(Some(&title)).1, "ru");
        c.set_title_audio(&id, Some("ru"));
        let left = c.in_chosen_audio(&id, "movie", both, true);
        assert_eq!(names(left), [dub.title.as_str()]);
        Ok(())
    }

    #[test]
    fn track_languages_are_listed_once() {
        let tags = ["jpn", "eng", "en-US", "und", ""];
        assert_eq!(codes(tags.into_iter()), ["ja", "en"]);
    }
}
