//! Controller wiring for subtitles made from speech (`E5`): the model download
//! (only on the viewer's click), the transcription run and its translation.

use std::path::PathBuf;

use crate::transcribe::{self, Line, Output, Translator, WhisperModel};

use super::view::{WhisperModelView, WhisperView};
use super::{CatalogReply, Controller};

/// Answers from the background tasks.
pub(super) enum WhisperReply {
    /// Bytes downloaded so far.
    Progress(WhisperModel, u64),
    /// A download finished or failed.
    Downloaded(WhisperModel, anyhow::Result<()>),
    /// How far the transcription is.
    Status(String),
    /// The subtitle file for the video it names, or why there is none.
    Made(Option<String>, anyhow::Result<PathBuf>),
}

impl Controller {
    /// The model to transcribe with: the chosen one when downloaded, else any.
    fn whisper_model_path(&self, output: Output) -> Option<PathBuf> {
        let chosen = self.library.settings.whisper_model;
        std::iter::once(chosen)
            .chain(WhisperModel::ALL)
            .filter(|m| output != Output::English || m.translates())
            .map(|m| m.path(&self.models_dir))
            .find(|p| p.is_file())
    }

    pub(super) fn whisper_view(&self) -> WhisperView {
        let models = WhisperModel::ALL
            .iter()
            .map(|&model| WhisperModelView {
                model,
                label: model.label(),
                size: model.size(),
                downloaded: model.path(&self.models_dir).is_file(),
            })
            .collect();
        WhisperView {
            available: transcribe::AVAILABLE,
            models,
            downloading: self
                .whisper_download
                .map(|(m, done)| (m, fraction(done, m.size()))),
            busy: self.whisper_busy,
            status: self.whisper_status.clone(),
            translator_ready: self.library.settings.translator.ready(),
            translate_target: self.library.settings.translator.target.trim().to_owned(),
            models_bytes: self.whisper_models_bytes,
        }
    }

    /// Downloads a speech model, which the viewer asked for by clicking.
    pub(super) fn download_whisper_model(&mut self, model: WhisperModel) {
        if self.whisper_download.is_some() {
            return;
        }
        self.whisper_download = Some((model, 0));
        self.whisper_status = None;
        let dir = self.models_dir.clone();
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let step = model.size() / 100;
            let mut next = step;
            let progress_tx = tx.clone();
            let result = transcribe::download(model, &dir, |done| {
                if done >= next {
                    next = done + step;
                    let _full_queue_skips_a_tick = progress_tx
                        .try_send(CatalogReply::Whisper(WhisperReply::Progress(model, done)));
                }
            })
            .await;
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::Whisper(WhisperReply::Downloaded(
                    model, result,
                )))
                .await;
        });
        self.publish();
    }

    /// Deletes a downloaded speech model.
    pub(super) fn delete_whisper_model(&mut self, model: WhisperModel) {
        if let Err(e) = std::fs::remove_file(model.path(&self.models_dir)) {
            self.whisper_status = Some(format!("Couldn't delete the model: {e}"));
        }
        self.whisper_models_bytes = transcribe::models_on_disk(&self.models_dir);
        self.publish();
    }

    /// Makes subtitles for the playing video from its speech.
    pub(super) fn make_subtitles(&mut self, output: Output) {
        if self.whisper_busy {
            return;
        }
        let problem = if !transcribe::AVAILABLE {
            Some("This build doesn't include speech-to-text.")
        } else if output == Output::Translated && !self.library.settings.translator.ready() {
            Some("Set up a translation service in Settings first.")
        } else {
            None
        };
        let model = self.whisper_model_path(output);
        let source = self.active_media_source();
        let (Some(model), Some(source), None) = (model, source, problem) else {
            let fallback = if self.active_media_source().is_none() {
                "Start playing a video first."
            } else if self.whisper_model_path(Output::Spoken).is_some() {
                "Only the Light model can turn speech into English. Download it in Settings."
            } else {
                "Download a speech model in Settings first."
            };
            self.whisper_status = Some(problem.unwrap_or(fallback).to_owned());
            self.publish();
            return;
        };
        self.whisper_busy = true;
        self.whisper_status = Some("Loading the speech model…".to_owned());
        let translator = self.library.settings.translator.clone();
        let dir = self.subtitles_dir.clone();
        let tx = self.catalog_tx.clone();
        let video = self.playing_token();
        tokio::spawn(async move {
            let made = make(model, source, output, translator, dir, tx.clone()).await;
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::Whisper(WhisperReply::Made(video, made)))
                .await;
        });
        self.publish();
    }

    pub(super) fn handle_whisper_reply(&mut self, reply: WhisperReply) {
        match reply {
            WhisperReply::Progress(model, done) => {
                if self.whisper_download.is_some_and(|(m, _)| m == model) {
                    self.whisper_download = Some((model, done));
                }
            }
            WhisperReply::Downloaded(model, result) => {
                self.whisper_download = None;
                self.whisper_models_bytes = transcribe::models_on_disk(&self.models_dir);
                self.whisper_status = Some(match result {
                    Ok(()) => format!("{} is ready.", model.label()),
                    Err(e) => format!("The download failed: {e:#}"),
                });
            }
            WhisperReply::Status(status) => {
                if self.whisper_busy {
                    self.whisper_status = Some(status);
                }
            }
            WhisperReply::Made(video, result) => {
                self.whisper_busy = false;
                self.whisper_status = Some(match result {
                    Ok(_) if self.playing_token() != video => {
                        "Made, but another video is playing now.".to_owned()
                    }
                    Ok(path) => self.player.as_ref().map_or_else(
                        || "Made, but nothing is playing now.".to_owned(),
                        |player| match player.add_subtitle(&path.to_string_lossy()) {
                            Ok(()) => "Subtitles made from speech are on.".to_owned(),
                            Err(e) => format!("Couldn't load them: {e}"),
                        },
                    ),
                    Err(e) => format!("Couldn't make subtitles: {e:#}"),
                });
            }
        }
    }
}

/// How much of `total` is `done`, from 0 to 1.
#[expect(
    clippy::cast_precision_loss,
    reason = "a progress bar needs no more than f32 precision"
)]
fn fraction(done: u64, total: u64) -> f32 {
    done.min(total) as f32 / total.max(1) as f32
}

/// Transcribes the whole video in chunks, translates when asked, and writes
/// the `.srt`.
async fn make(
    model: PathBuf,
    source: String,
    output: Output,
    translator: Translator,
    dir: PathBuf,
    tx: tokio::sync::mpsc::Sender<CatalogReply>,
) -> anyhow::Result<PathBuf> {
    let english = output == Output::English;
    let status_tx = tx.clone();
    let mut lines = tokio::task::spawn_blocking(move || {
        transcribe_all(&model, &source, english, |status| {
            let _closed_receiver_is_fine =
                status_tx.blocking_send(CatalogReply::Whisper(WhisperReply::Status(status)));
        })
    })
    .await??;
    anyhow::ensure!(!lines.is_empty(), "no speech was found");
    if output == Output::Translated {
        let _closed_receiver_is_fine = tx
            .send(CatalogReply::Whisper(WhisperReply::Status(
                "Translating…".to_owned(),
            )))
            .await;
        let texts: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
        let translated = transcribe::translate(&translator, &texts).await?;
        for (line, text) in lines.iter_mut().zip(translated) {
            line.text = text;
        }
    }
    tokio::fs::create_dir_all(&dir).await?;
    let path = dir.join(format!("speech_{}.srt", crate::library::now_secs()));
    tokio::fs::write(&path, transcribe::to_srt(&lines)).await?;
    Ok(path)
}

#[cfg(feature = "whisper")]
fn transcribe_all(
    model: &std::path::Path,
    source: &str,
    english: bool,
    mut status: impl FnMut(String),
) -> anyhow::Result<Vec<Line>> {
    let transcriber = transcribe::Transcriber::load(model)?;
    let full_chunk = usize::try_from(transcribe::CHUNK_SECS * 16_000).unwrap_or(usize::MAX);
    let mut lines = Vec::new();
    let mut start = 0u32;
    loop {
        status(format!("Listening… {} min done", start / 60));
        let audio = transcribe::audio_chunk(source, start, transcribe::CHUNK_SECS)?;
        if audio.len() < 16_000 {
            break;
        }
        lines.extend(transcriber.run(&audio, english, u64::from(start) * 1000)?);
        start += transcribe::CHUNK_SECS;
        // A chunk can come out a little short without the video being over.
        if audio.len() + 32_000 < full_chunk {
            break;
        }
    }
    Ok(lines)
}

#[cfg(not(feature = "whisper"))]
fn transcribe_all(
    _model: &std::path::Path,
    _source: &str,
    _english: bool,
    _status: impl FnMut(String),
) -> anyhow::Result<Vec<Line>> {
    anyhow::bail!("this build doesn't include speech-to-text")
}
