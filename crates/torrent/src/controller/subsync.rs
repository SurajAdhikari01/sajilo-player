//! Controller wiring for `E4` MIT subtitle auto-sync (`earshot` + `rustfft` + RANSAC).

use std::path::PathBuf;

use crate::player::TrackKind;
use crate::stream_server;
use crate::subsync::{
    self, align_timelines, parse_ass_cues, parse_srt_cues, rasterize_cues, shift_ass, shift_srt,
    vad_speech_probs,
};

use super::{CatalogReply, Controller};

/// Result of an async speech-to-subtitle alignment run.
pub(super) enum SubSyncOutcome {
    Delay {
        offset_secs: f64,
    },
    Replaced {
        path: String,
        slope: f64,
        offset_secs: f64,
    },
}

impl Controller {
    /// Returns the URL or local path of the currently playing video.
    pub(super) fn active_media_source(&self) -> Option<String> {
        if let Some(url) = &self.playing_direct_url {
            return Some(url.clone());
        }
        let (show_id, file_id) = self.playing.as_ref()?;
        let loaded = self.loaded.get(show_id)?;
        let video = loaded.videos.iter().find(|v| v.file_id == *file_id)?;
        Some(stream_server::url(
            self.stream_addr,
            loaded.handle.id(),
            *file_id,
            &video.path,
        ))
    }

    /// Aligns the currently selected subtitle track to the video's speech via `earshot` + `rustfft`.
    pub(super) fn start_subsync(&mut self) {
        if self.subsync_busy {
            return;
        }
        let Some(media_src) = self.active_media_source() else {
            self.subsync_status = Some("Start playing a video first".to_owned());
            self.publish();
            return;
        };
        let sub_tracks: Vec<_> = self
            .file
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Subtitle)
            .collect();
        let Some((sub_idx, selected)) = sub_tracks.iter().enumerate().find(|(_, t)| t.selected)
        else {
            self.subsync_status = Some("Select a subtitle track first".to_owned());
            self.publish();
            return;
        };
        let external = selected.external_filename.clone();
        let is_ass = selected.codec.eq_ignore_ascii_case("ass")
            || selected.codec.eq_ignore_ascii_case("ssa")
            || external.as_deref().is_some_and(|p| {
                std::path::Path::new(p)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("ass") || e.eq_ignore_ascii_case("ssa"))
            });
        let subtitles_dir = self.subtitles_dir.clone();
        let tx = self.catalog_tx.clone();

        self.subsync_busy = true;
        self.subsync_status = Some("Analyzing speech...".to_owned());
        self.publish();

        tokio::spawn(async move {
            let res = run_subsync(media_src, external, sub_idx, is_ass, subtitles_dir).await;
            let _ = tx.send(CatalogReply::SubSync(res)).await;
        });
    }

    /// Applies the computed subtitle offset or framerate-corrected file to `mpv`.
    pub(super) fn on_subsync_reply(&mut self, result: anyhow::Result<SubSyncOutcome>) {
        self.subsync_busy = false;
        match result {
            Ok(SubSyncOutcome::Delay { offset_secs }) => {
                if let Some(player) = &self.player
                    && let Err(e) = player.set_sub_delay(offset_secs)
                {
                    self.subsync_status =
                        Some(format!("Couldn't apply delay: {}", crate::plain::why(&e)));
                } else {
                    self.subsync_status = Some(format!("Synced ({offset_secs:+.1} s)"));
                }
            }
            Ok(SubSyncOutcome::Replaced {
                path,
                slope,
                offset_secs,
            }) => {
                if let Some(player) = &self.player {
                    let _ = player.set_sub_delay(0.0);
                    if let Err(e) = player.add_subtitle(&path) {
                        self.subsync_status = Some(format!(
                            "Couldn't load synced subtitle: {}",
                            crate::plain::why(&e)
                        ));
                        return;
                    }
                }
                self.subsync_status = Some(format!("Synced ({slope:.3}x, {offset_secs:+.1} s)"));
            }
            Err(err) => {
                self.subsync_status = Some(format!("Sync failed: {}", crate::plain::why(&err)));
            }
        }
    }
}

async fn run_subsync(
    media_src: String,
    external: Option<String>,
    sub_idx: usize,
    is_ass: bool,
    subtitles_dir: PathBuf,
) -> anyhow::Result<SubSyncOutcome> {
    let sub_text = match external {
        Some(path) if path.starts_with("http://") || path.starts_with("https://") => {
            reqwest::get(&path)
                .await?
                .error_for_status()?
                .text()
                .await?
        }
        Some(path) => tokio::fs::read_to_string(&path).await?,
        None => subsync::extract_subtitle_srt(&media_src, sub_idx).await?,
    };
    let pcm = subsync::extract_pcm_16k(&media_src, 600).await?;
    let outcome = tokio::task::spawn_blocking(move || -> anyhow::Result<SubSyncOutcome> {
        let audio = vad_speech_probs(&pcm);
        let cues = if is_ass {
            parse_ass_cues(&sub_text)
        } else {
            parse_srt_cues(&sub_text)
        };
        if cues.is_empty() {
            anyhow::bail!("No timed cues found in the selected subtitle track");
        }
        let subs = rasterize_cues(&cues, audio.len());
        let fit = align_timelines(&audio, &subs)
            .ok_or_else(|| anyhow::anyhow!("Not enough speech or cues to align"))?;
        if (fit.slope - 1.0).abs() < 0.002 {
            Ok(SubSyncOutcome::Delay {
                offset_secs: fit.offset_secs,
            })
        } else {
            let (ext, shifted) = if is_ass {
                ("ass", shift_ass(&sub_text, fit.slope, fit.offset_secs))
            } else {
                ("srt", shift_srt(&sub_text, fit.slope, fit.offset_secs))
            };
            std::fs::create_dir_all(&subtitles_dir)?;
            let out_path =
                subtitles_dir.join(format!("synced_{}.{ext}", crate::library::now_secs()));
            std::fs::write(&out_path, shifted)?;
            Ok(SubSyncOutcome::Replaced {
                path: out_path.to_string_lossy().into_owned(),
                slope: fit.slope,
                offset_secs: fit.offset_secs,
            })
        }
    })
    .await??;
    Ok(outcome)
}
