//! Controller wiring for learning a language from subtitles: looking words up
//! and keeping them.

use super::{CatalogReply, Controller};
use crate::words::{Found, Lookup, SavedWord, look_up};

impl Controller {
    /// Looks up `word` of `line`, which the viewer clicked.
    pub(super) fn look_up_word(&mut self, word: String, line: String, language: String) {
        self.lookup = Some(Lookup {
            word: word.clone(),
            line: line.clone(),
            busy: true,
            ..Lookup::default()
        });
        let translator = self.library.settings.translator.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let found = look_up(&word, &line, &language, &translator).await;
            let _closed_receiver_is_fine = tx.send(CatalogReply::Word(word, line, found)).await;
        });
        self.publish();
    }

    pub(super) fn on_word(&mut self, word: &str, line: &str, found: anyhow::Result<Found>) {
        // Another word was clicked, or the card closed, meanwhile.
        let Some(lookup) = self
            .lookup
            .as_mut()
            .filter(|l| l.busy && l.word == word && l.line == line)
        else {
            return;
        };
        lookup.busy = false;
        match found {
            Ok(found) => {
                lookup.meanings = found.meanings;
                lookup.line_meaning = found.line_meaning;
            }
            Err(e) => {
                tracing::info!(error = format!("{e:#}"), "looking up a word");
                lookup.problem = Some(format!("Nothing found: {}.", crate::plain::why(&e)));
            }
        }
        self.publish();
    }

    /// Hides the word's card.
    pub(super) fn close_lookup(&mut self) {
        if self.lookup.take().is_some() {
            self.publish();
        }
    }

    /// Keeps the word shown, with its line. A private session doesn't say
    /// what was being watched.
    pub(super) fn keep_word(&mut self) {
        let Some(lookup) = self.lookup.clone().filter(|l| !l.busy) else {
            return;
        };
        let title = self
            .playing_title_id()
            .filter(|_| self.private.is_none())
            .and_then(|id| self.library.title(&id).map(|t| t.name.clone()))
            .unwrap_or_default();
        let kept = SavedWord {
            word: lookup.word,
            meaning: lookup.meanings.join("; "),
            line: lookup.line,
            line_meaning: lookup.line_meaning.unwrap_or_default(),
            title,
            at: crate::library::now_secs(),
        };
        self.library.words.retain(|w| w.word != kept.word);
        self.library.words.push(kept);
        self.dirty = true;
        self.publish();
    }

    /// Drops a kept word.
    pub(super) fn forget_word(&mut self, word: &str) {
        self.library.words.retain(|w| w.word != word);
        self.dirty = true;
        self.publish();
    }
}
