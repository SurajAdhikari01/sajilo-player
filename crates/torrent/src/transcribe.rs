//! Subtitles made on this computer from a video's speech (`E5`).
//!
//! `whisper.cpp` (through `whisper-rs`, behind the `whisper` feature) turns
//! speech into timed lines, or straight into English with its translate mode.
//! Its model is downloaded only when the viewer clicks for it.
//!
//! Other languages go through a translation service the viewer runs or pays
//! for themselves: `LibreTranslate` (their own server, or a paid key for a
//! hosted one) or a local `Ollama`. Sajilo bundles no translation server.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Whether this build can transcribe (built with the `whisper` feature).
pub const AVAILABLE: bool = cfg!(feature = "whisper");

/// How much audio is transcribed at a time, in seconds.
pub const CHUNK_SECS: u32 = 300;

/// A speech model the viewer can download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum WhisperModel {
    /// `large-v3-turbo`, 5-bit: best quality, wants a GPU.
    #[default]
    Turbo,
    /// `small`: lighter, for older computers.
    Small,
}

impl WhisperModel {
    /// Every model, for Settings.
    pub const ALL: [Self; 2] = [Self::Turbo, Self::Small];

    /// Its file name.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Turbo => "ggml-large-v3-turbo-q5_0.bin",
            Self::Small => "ggml-small.bin",
        }
    }

    /// Its size in bytes, to show before downloading.
    #[must_use]
    pub const fn size(self) -> u64 {
        match self {
            Self::Turbo => 574_041_195,
            Self::Small => 487_601_967,
        }
    }

    /// Its name in Settings.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Turbo => "Best (large-v3-turbo)",
            Self::Small => "Light (small)",
        }
    }

    /// Whether it can turn other languages into English. The turbo model was
    /// never taught to: it writes down what was said.
    #[must_use]
    pub const fn translates(self) -> bool {
        matches!(self, Self::Small)
    }

    /// Where it downloads from.
    #[must_use]
    pub fn url(self) -> String {
        format!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{}",
            self.file_name()
        )
    }

    /// Where it is kept.
    #[must_use]
    pub fn path(self, dir: &Path) -> PathBuf {
        dir.join(self.file_name())
    }
}

/// The bytes the downloaded models take, for the storage meter.
#[must_use]
pub fn models_on_disk(dir: &Path) -> u64 {
    WhisperModel::ALL
        .iter()
        .filter_map(|m| std::fs::metadata(m.path(dir)).ok())
        .map(|m| m.len())
        .sum()
}

/// The language subtitles are made in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Output {
    /// What is spoken.
    Spoken,
    /// English, by Whisper's translate mode.
    English,
    /// Another language, through the viewer's translation service.
    Translated,
}

/// One timed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Start, in milliseconds.
    pub start_ms: u64,
    /// End, in milliseconds.
    pub end_ms: u64,
    /// What is said.
    pub text: String,
}

fn srt_time(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// The lines as an `.srt` file, skipping empty ones.
#[must_use]
pub fn to_srt(lines: &[Line]) -> String {
    let mut out = String::new();
    for (n, line) in lines
        .iter()
        .filter(|l| !l.text.trim().is_empty())
        .enumerate()
    {
        let _infallible = write!(
            out,
            "{}\n{} --> {}\n{}\n\n",
            n + 1,
            srt_time(line.start_ms),
            srt_time(line.end_ms.max(line.start_ms + 1)),
            line.text.trim()
        );
    }
    out
}

/// Whether Whisper produced a placeholder rather than speech (`[Music]`,
/// `(silence)`, `♪`), which is left out.
#[must_use]
pub fn is_placeholder(text: &str) -> bool {
    let t = text.trim();
    t.is_empty()
        || t.chars().all(|c| matches!(c, '♪' | '♫' | ' ' | '.'))
        || (t.starts_with('[') && t.ends_with(']'))
        || (t.starts_with('(') && t.ends_with(')'))
}

/// `secs` seconds of 16 kHz mono audio from `start` seconds in, as samples
/// in -1..1. Empty past the end of the video.
///
/// # Errors
/// Fails when `ffmpeg` can't be started or fails.
pub fn audio_chunk(source: &str, start: u32, secs: u32) -> anyhow::Result<Vec<f32>> {
    let output = crate::tools::command("ffmpeg")?
        .args([
            "-v",
            "error",
            "-ss",
            &start.to_string(),
            "-t",
            &secs.to_string(),
        ])
        .args([
            "-i", source, "-vn", "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .context("starting ffmpeg")?;
    anyhow::ensure!(
        output.status.success(),
        "ffmpeg couldn't read the audio: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect())
}

/// A translation service the viewer brings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TranslatorKind {
    /// None set up.
    #[default]
    Off,
    /// A `LibreTranslate` server (`/translate`).
    LibreTranslate,
    /// A local `Ollama` (`/api/generate`).
    Ollama,
}

/// The viewer's translation service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Translator {
    /// Which kind.
    pub kind: TranslatorKind,
    /// Its address, e.g. `http://localhost:5000`.
    pub url: String,
    /// `LibreTranslate` key, when the server wants one.
    pub api_key: String,
    /// `Ollama` model, e.g. `llama3.1`.
    pub model: String,
    /// Language to translate into (ISO 639-1, e.g. `es`).
    pub target: String,
}

impl Translator {
    /// Whether it is set up enough to use.
    #[must_use]
    pub fn ready(&self) -> bool {
        let base = !self.url.trim().is_empty() && !self.target.trim().is_empty();
        match self.kind {
            TranslatorKind::Off => false,
            TranslatorKind::LibreTranslate => base,
            TranslatorKind::Ollama => base && !self.model.trim().is_empty(),
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.url.trim().trim_end_matches('/'))
    }
}

/// How many lines go to the service at once.
const BATCH: usize = 40;

/// The `LibreTranslate` request for `lines`.
#[must_use]
pub fn libre_request(lines: &[String], translator: &Translator) -> Value {
    let mut body = json!({
        "q": lines,
        "source": "auto",
        "target": translator.target.trim(),
        "format": "text",
    });
    if !translator.api_key.trim().is_empty() {
        body["api_key"] = Value::String(translator.api_key.trim().to_owned());
    }
    body
}

/// The translations in a `LibreTranslate` answer, one per line asked.
///
/// # Errors
/// Fails when the answer has an error or a different number of lines.
pub fn libre_response(body: &Value, asked: usize) -> anyhow::Result<Vec<String>> {
    if let Some(error) = body.get("error").and_then(Value::as_str) {
        anyhow::bail!("LibreTranslate: {error}");
    }
    let out: Vec<String> = match body.get("translatedText") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| v.as_str().unwrap_or_default().to_owned())
            .collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    };
    anyhow::ensure!(
        out.len() == asked,
        "LibreTranslate answered {} of {asked} lines",
        out.len()
    );
    Ok(out)
}

/// The `Ollama` prompt for `lines`: numbered, one per line, so the answer can
/// be matched back.
#[must_use]
pub fn ollama_prompt(lines: &[String], target: &str) -> String {
    let mut prompt = format!(
        "Translate these numbered subtitle lines into the language with ISO code \
         \"{target}\". Answer with the same numbers, one line each, and nothing else.\n\n"
    );
    for (i, line) in lines.iter().enumerate() {
        let _infallible = writeln!(prompt, "{}. {}", i + 1, line.replace('\n', " "));
    }
    prompt
}

/// The numbered lines of an `Ollama` answer; a line it skipped keeps `fallback`.
#[must_use]
pub fn ollama_lines(answer: &str, fallback: &[String]) -> Vec<String> {
    let mut out = fallback.to_vec();
    for row in answer.lines() {
        let Some((number, text)) = row.trim().split_once(['.', ')']) else {
            continue;
        };
        if let Ok(n) = number.trim().parse::<usize>()
            && let Some(slot) = n.checked_sub(1).and_then(|i| out.get_mut(i))
            && !text.trim().is_empty()
        {
            text.trim().clone_into(slot);
        }
    }
    out
}

/// Translates `lines` through the viewer's service, in batches.
///
/// # Errors
/// Fails on network errors or a refusing service.
pub async fn translate(translator: &Translator, lines: &[String]) -> anyhow::Result<Vec<String>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;
    let mut out = Vec::with_capacity(lines.len());
    for batch in lines.chunks(BATCH) {
        match translator.kind {
            TranslatorKind::Off => anyhow::bail!("no translation service is set up"),
            TranslatorKind::LibreTranslate => {
                let body: Value = client
                    .post(translator.endpoint("/translate"))
                    .json(&libre_request(batch, translator))
                    .send()
                    .await
                    .context("contacting LibreTranslate")?
                    .json()
                    .await?;
                out.extend(libre_response(&body, batch.len())?);
            }
            TranslatorKind::Ollama => {
                let body: Value = client
                    .post(translator.endpoint("/api/generate"))
                    .json(&json!({
                        "model": translator.model.trim(),
                        "prompt": ollama_prompt(batch, translator.target.trim()),
                        "stream": false,
                    }))
                    .send()
                    .await
                    .context("contacting Ollama")?
                    .error_for_status()?
                    .json()
                    .await?;
                let answer = body
                    .get("response")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                out.extend(ollama_lines(answer, batch));
            }
        }
    }
    Ok(out)
}

/// Downloads `model` into `dir` (through a `.part` file), calling `progress`
/// with the bytes so far.
///
/// # Errors
/// Fails on network or disk errors; the partial file is removed.
pub async fn download(
    model: WhisperModel,
    dir: &Path,
    mut progress: impl FnMut(u64),
) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt as _;
    tokio::fs::create_dir_all(dir).await?;
    let part = dir.join(format!("{}.part", model.file_name()));
    let result = async {
        let mut response = reqwest::get(model.url()).await?.error_for_status()?;
        let mut file = tokio::fs::File::create(&part).await?;
        let mut done = 0u64;
        while let Some(chunk) = response.chunk().await? {
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            progress(done);
        }
        file.flush().await?;
        anyhow::ensure!(done == model.size(), "the download stopped short");
        tokio::fs::rename(&part, model.path(dir)).await?;
        anyhow::Ok(())
    }
    .await;
    if result.is_err() {
        tokio::fs::remove_file(&part).await.ok();
    }
    result
}

/// Speech to timed lines with `whisper.cpp`: loaded once, fed in chunks.
#[cfg(feature = "whisper")]
pub struct Transcriber {
    ctx: whisper_rs::WhisperContext,
}

#[cfg(feature = "whisper")]
impl Transcriber {
    /// Loads the model (on the GPU where there is one).
    ///
    /// # Errors
    /// Fails when the model file can't be loaded.
    pub fn load(model_path: &Path) -> anyhow::Result<Self> {
        let ctx = whisper_rs::WhisperContext::new_with_params(
            model_path,
            whisper_rs::WhisperContextParameters::default(),
        )
        .map_err(|e| anyhow::anyhow!("loading the speech model: {e}"))?;
        Ok(Self { ctx })
    }

    /// The lines spoken in `audio` (16 kHz mono), shifted by `offset_ms`.
    ///
    /// # Errors
    /// Fails when `whisper.cpp` does.
    pub fn run(&self, audio: &[f32], english: bool, offset_ms: u64) -> anyhow::Result<Vec<Line>> {
        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| anyhow::anyhow!("starting the speech model: {e}"))?;
        let mut params =
            whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("auto"));
        params.set_translate(english);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        params.set_n_threads(i32::try_from(threads.min(8)).unwrap_or(4));
        state
            .full(params, audio)
            .map_err(|e| anyhow::anyhow!("transcribing: {e}"))?;
        let mut lines = Vec::new();
        for i in 0..state.full_n_segments() {
            let Some(segment) = state.get_segment(i) else {
                continue;
            };
            let text = segment
                .to_str_lossy()
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_default();
            if is_placeholder(&text) {
                continue;
            }
            let cs = |t: i64| u64::try_from(t).unwrap_or(0) * 10 + offset_ms;
            lines.push(Line {
                start_ms: cs(segment.start_timestamp()),
                end_ms: cs(segment.end_timestamp()),
                text: text.trim().to_owned(),
            });
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_have_their_published_sizes() {
        assert_eq!(WhisperModel::Turbo.size() / (1024 * 1024), 547);
        assert!(WhisperModel::Small.url().ends_with("/ggml-small.bin"));
        assert_eq!(
            WhisperModel::Turbo.path(Path::new("m")),
            Path::new("m").join("ggml-large-v3-turbo-q5_0.bin")
        );
    }

    #[test]
    fn writes_srt() {
        let lines = vec![
            Line {
                start_ms: 1_500,
                end_ms: 3_250,
                text: " Hello there. ".to_owned(),
            },
            Line {
                start_ms: 3_600_000 + 61_001,
                end_ms: 3_600_000 + 62_000,
                text: "Bye".to_owned(),
            },
        ];
        assert_eq!(
            to_srt(&lines),
            "1\n00:00:01,500 --> 00:00:03,250\nHello there.\n\n2\n01:01:01,001 --> 01:01:02,000\nBye\n\n"
        );
    }

    #[test]
    fn drops_placeholders() {
        assert!(is_placeholder(" [Music] "));
        assert!(is_placeholder("(upbeat music)"));
        assert!(is_placeholder("♪ ♪"));
        assert!(!is_placeholder("I'm here."));
    }

    #[test]
    fn talks_to_libretranslate() -> anyhow::Result<()> {
        let t = Translator {
            kind: TranslatorKind::LibreTranslate,
            url: "http://localhost:5000/".to_owned(),
            target: "es".to_owned(),
            ..Translator::default()
        };
        assert!(t.ready());
        assert_eq!(t.endpoint("/translate"), "http://localhost:5000/translate");
        let lines = vec!["Hello".to_owned(), "Bye".to_owned()];
        let req = libre_request(&lines, &t);
        assert_eq!(req["target"], "es");
        assert!(req.get("api_key").is_none());
        let answer: Value = serde_json::from_str(r#"{"translatedText":["Hola","Adiós"]}"#)?;
        assert_eq!(libre_response(&answer, 2)?, vec!["Hola", "Adiós"]);
        assert!(libre_response(&answer, 3).is_err());
        let refused: Value = serde_json::from_str(r#"{"error":"Invalid API key"}"#)?;
        assert!(libre_response(&refused, 1).is_err());
        Ok(())
    }

    #[test]
    fn reads_numbered_ollama_answers() {
        let asked = vec!["Hello".to_owned(), "Bye".to_owned(), "Wait".to_owned()];
        let prompt = ollama_prompt(&asked, "fr");
        assert!(prompt.contains("1. Hello\n2. Bye\n3. Wait\n"));
        let got = ollama_lines("1. Bonjour\n2) Au revoir\nnoise", &asked);
        assert_eq!(got, vec!["Bonjour", "Au revoir", "Wait"]);
        let ollama = Translator {
            kind: TranslatorKind::Ollama,
            url: "http://localhost:11434".to_owned(),
            target: "fr".to_owned(),
            ..Translator::default()
        };
        assert!(!ollama.ready(), "a model must be named");
    }

    #[test]
    fn translator_round_trips_with_defaults() -> anyhow::Result<()> {
        let t: Translator = serde_json::from_str(r#"{"kind":"Ollama","url":"x"}"#)?;
        assert_eq!(t.kind, TranslatorKind::Ollama);
        assert_eq!(t.target, "");
        let back: Translator = serde_json::from_str(&serde_json::to_string(&t)?)?;
        assert_eq!(back, t);
        Ok(())
    }
}
