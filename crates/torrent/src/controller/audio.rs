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

    /// The language chosen for a title and the one it was made in.
    fn audio_wanted(&self, title_id: &str) -> Option<(String, Option<String>)> {
        let title = self.library.title(title_id).or_else(|| {
            let open = self.detail.title.as_ref();
            open.filter(|t| t.id == title_id)
        })?;
        let chosen = audio::chosen(title, &self.library.settings.audio_languages)?;
        Some((chosen, audio::original(title).map(str::to_owned)))
    }

    /// Whether `candidate` can be heard in the language chosen for the title.
    fn audio_fit(
        &self,
        (title_id, video_key): (&str, &str),
        (language, original): &(String, Option<String>),
        candidate: &Candidate,
    ) -> Fit {
        // The tracks of a copy here are known, whatever its name says.
        if candidate.local
            && let Some(here) = self.audio_here(title_id, video_key)
        {
            return if here.contains(language) {
                Fit::Yes
            } else {
                Fit::No
            };
        }
        audio::candidate_fit(candidate, language, original.as_deref())
    }

    /// Puts the versions in the language chosen for the title first.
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

    /// Leaves only the versions in the language chosen for the title. All of
    /// them when it has none chosen, or, with `or_any`, when none has it.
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

    #[test]
    fn track_languages_are_listed_once() {
        let tags = ["jpn", "eng", "en-US", "und", ""];
        assert_eq!(codes(tags.into_iter()), ["ja", "en"]);
    }
}
