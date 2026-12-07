//! Pure-Rust MIT/Apache-2.0 audio-to-subtitle alignment (`E4`).
//!
//! Uses `earshot` (minGRU VAD) on 16 kHz mono PCM extracted by `ffmpeg`,
//! rasterizes `.srt`/`.ass` cues onto the same 16 ms grid, runs global FFT
//! cross-correlation via `rustfft`, and fits `t' = a * t + b` with RANSAC
//! to handle both constant offsets and framerate drift (e.g. 23.976 vs 25 fps).

use std::process::Stdio;
use std::sync::Arc;

use anyhow::Context as _;
use earshot::Detector;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

/// 16 ms frame duration at 16 kHz (256 samples).
pub const FRAME_SAMPLES: usize = 256;
/// Sample rate expected by `earshot`.
pub const SAMPLE_RATE: usize = 16_000;
/// Frame period in seconds (`256 / 16000 = 0.016`).
pub const FRAME_SECS: f64 = 0.016;

/// Fitted linear alignment `t_audio = slope * t_sub + offset_secs`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncFit {
    /// Time scale factor (`1.0` for constant offset; `~0.959` or `~1.0427` for 23.976/25 fps drift).
    pub slope: f64,
    /// Constant shift in seconds (`> 0` means subtitles were early and should move later).
    pub offset_secs: f64,
    /// Number of windowed correlation peaks supporting the fit.
    pub inliers: usize,
    /// Normalized peak correlation in `0.0..=1.0`.
    pub confidence: f64,
}

/// A parsed subtitle cue interval in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    /// Start timestamp in seconds.
    pub start_secs: f64,
    /// End timestamp in seconds.
    pub end_secs: f64,
}

/// Computes per-frame (16 ms) speech probabilities `[0.0, 1.0]` from 16 kHz mono PCM.
#[must_use]
pub fn vad_speech_probs(pcm_16k: &[i16]) -> Vec<f32> {
    let mut detector = Detector::default_boxed();
    pcm_16k
        .as_chunks::<FRAME_SAMPLES>()
        .0
        .iter()
        .map(|frame| detector.predict_i16(frame).clamp(0.0, 1.0))
        .collect()
}

/// Parses `.srt` cue intervals into seconds.
#[must_use]
pub fn parse_srt_cues(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    for line in text.lines() {
        let Some((left, right)) = line.split_once("-->") else {
            continue;
        };
        let right = right.split_whitespace().next().unwrap_or("");
        if let (Some(start), Some(end)) = (parse_srt_ts(left.trim()), parse_srt_ts(right.trim()))
            && end > start
        {
            cues.push(Cue {
                start_secs: start,
                end_secs: end,
            });
        }
    }
    cues
}

/// Parses `.ass` / `.ssa` `Dialogue:` cue intervals into seconds.
#[must_use]
pub fn parse_ass_cues(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let mut parts = rest.splitn(4, ',');
        let _layer = parts.next();
        let Some(start_s) = parts.next() else {
            continue;
        };
        let Some(end_s) = parts.next() else {
            continue;
        };
        if let (Some(start), Some(end)) = (parse_ass_ts(start_s.trim()), parse_ass_ts(end_s.trim()))
            && end > start
        {
            cues.push(Cue {
                start_secs: start,
                end_secs: end,
            });
        }
    }
    cues
}

/// Rasterizes subtitle cues onto a uniform `FRAME_SECS` (16 ms) activity vector.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped non-negative frame indices fit in usize"
)]
pub fn rasterize_cues(cues: &[Cue], total_frames: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; total_frames];
    for cue in cues {
        let start = (cue.start_secs / FRAME_SECS).floor().max(0.0) as usize;
        let end = (cue.end_secs / FRAME_SECS).ceil().max(0.0) as usize;
        for slot in out
            .iter_mut()
            .take(end.min(total_frames))
            .skip(start.min(total_frames))
        {
            *slot = 1.0;
        }
    }
    out
}

/// Aligns a speech-probability timeline `audio` against a subtitle activity timeline `subs`.
///
/// Returns `t_audio = slope * t_sub + offset_secs`, fitting both constant offset
/// via global FFT cross-correlation and optional framerate drift via windowed
/// cross-correlation + RANSAC.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "frame counts and lags fit comfortably in isize/usize/f64"
)]
pub fn align_timelines(audio: &[f32], subs: &[f32]) -> Option<SyncFit> {
    if audio.len() < 32 || subs.len() < 32 {
        return None;
    }
    let max_global_lag = (60.0 / FRAME_SECS) as isize;
    let (global_lag, global_conf) = fft_cross_correlate_bounded(audio, subs, max_global_lag);
    let global_offset = global_lag as f64 * FRAME_SECS;

    // Windowed cross-correlation + RANSAC for framerate drift when timeline >= 90 s.
    let win_frames = (60.0 / FRAME_SECS) as usize;
    let step_frames = (30.0 / FRAME_SECS) as usize;
    let n = audio.len().min(subs.len());
    if n < win_frames + step_frames {
        return Some(SyncFit {
            slope: 1.0,
            offset_secs: global_offset,
            inliers: 1,
            confidence: global_conf,
        });
    }

    let mut pairs: Vec<(f64, f64)> = Vec::new();
    let max_local_lag = (25.0 / FRAME_SECS) as isize;
    let mut pos = 0;
    while pos + win_frames <= n {
        let a_win = &audio[pos..pos + win_frames];
        // Shift subtitle window by global_lag so local search stays within +/-25s.
        let sub_start =
            (pos as isize - global_lag).clamp(0, (subs.len() - win_frames) as isize) as usize;
        let s_win = &subs[sub_start..sub_start + win_frames];
        if energy(a_win) > 1.0 && energy(s_win) > 1.0 {
            let (local_lag, conf) = fft_cross_correlate_bounded(a_win, s_win, max_local_lag);
            if conf > 0.12 {
                let t_sub = (sub_start + win_frames / 2) as f64 * FRAME_SECS;
                let t_audio =
                    (pos as isize + win_frames as isize / 2 + local_lag) as f64 * FRAME_SECS;
                pairs.push((t_sub, t_audio));
            }
        }
        pos += step_frames;
    }

    if pairs.len() >= 3
        && let Some((slope, offset, inliers)) = ransac_line(&pairs, 0.25)
        && inliers >= 3
    {
        return Some(SyncFit {
            slope,
            offset_secs: offset,
            inliers,
            confidence: global_conf,
        });
    }

    Some(SyncFit {
        slope: 1.0,
        offset_secs: global_offset,
        inliers: 1,
        confidence: global_conf,
    })
}

/// Pure-Rust RANSAC fitting `t_audio = slope * t_sub + offset` (~40 LOC).
#[expect(clippy::cast_precision_loss, reason = "inlier count fits in f64")]
fn ransac_line(pairs: &[(f64, f64)], threshold_secs: f64) -> Option<(f64, f64, usize)> {
    let mut best: Option<(f64, f64, usize)> = None;
    for i in 0..pairs.len() {
        for j in (i + 1)..pairs.len() {
            let (x1, y1) = pairs[i];
            let (x2, y2) = pairs[j];
            let dx = x2 - x1;
            if dx.abs() < 10.0 {
                continue;
            }
            let slope = (y2 - y1) / dx;
            if !(0.90..=1.10).contains(&slope) {
                continue;
            }
            let offset = slope.mul_add(-x1, y1);
            let inliers = pairs
                .iter()
                .filter(|&&(x, y)| (y - slope.mul_add(x, offset)).abs() <= threshold_secs)
                .count();
            if best.is_none_or(|(_, _, b)| inliers > b) {
                best = Some((slope, offset, inliers));
            }
        }
    }
    let (slope, offset, _) = best?;
    // Least-squares refinement over all inliers.
    let inlier_pts: Vec<(f64, f64)> = pairs
        .iter()
        .copied()
        .filter(|&(x, y)| (y - slope.mul_add(x, offset)).abs() <= threshold_secs)
        .collect();
    let count = inlier_pts.len();
    if count < 2 {
        return best;
    }
    let mean_x = inlier_pts.iter().map(|p| p.0).sum::<f64>() / count as f64;
    let mean_y = inlier_pts.iter().map(|p| p.1).sum::<f64>() / count as f64;
    let num: f64 = inlier_pts
        .iter()
        .map(|(x, y)| (x - mean_x) * (y - mean_y))
        .sum();
    let den: f64 = inlier_pts.iter().map(|(x, _)| (x - mean_x).powi(2)).sum();
    if den.abs() < 1e-9 {
        return best;
    }
    let refined_slope = (num / den).clamp(0.90, 1.10);
    let refined_offset = refined_slope.mul_add(-mean_x, mean_y);
    Some((refined_slope, refined_offset, count))
}

/// Global FFT cross-correlation returning `(lag_frames, normalized_peak)`.
///
/// Positive `lag_frames` means `audio` occurs later than `subs`, so `subs` should
/// be shifted by `+lag_frames * FRAME_SECS`.
#[must_use]
pub fn fft_cross_correlate(audio: &[f32], subs: &[f32]) -> (isize, f64) {
    fft_cross_correlate_bounded(audio, subs, isize::MAX)
}

#[expect(
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    reason = "FFT sizes are well within isize and f64 precision"
)]
fn fft_cross_correlate_bounded(audio: &[f32], subs: &[f32], max_lag: isize) -> (isize, f64) {
    let n_raw = audio.len() + subs.len();
    let n = n_raw.next_power_of_two();
    let a_mean = mean(audio);
    let s_mean = mean(subs);

    let mut fa: Vec<Complex<f64>> = vec![Complex::new(0.0, 0.0); n];
    let mut fs: Vec<Complex<f64>> = vec![Complex::new(0.0, 0.0); n];
    for (i, &v) in audio.iter().enumerate() {
        fa[i].re = f64::from(v) - a_mean;
    }
    for (i, &v) in subs.iter().enumerate() {
        fs[i].re = f64::from(v) - s_mean;
    }

    let mut planner = FftPlanner::<f64>::new();
    let fft = Arc::clone(&planner.plan_fft_forward(n));
    let ifft = Arc::clone(&planner.plan_fft_inverse(n));
    fft.process(&mut fa);
    fft.process(&mut fs);

    let mut prod: Vec<Complex<f64>> = fa.into_iter().zip(fs).map(|(a, s)| a * s.conj()).collect();
    ifft.process(&mut prod);

    let norm = (variance_sum(audio, a_mean) * variance_sum(subs, s_mean)).sqrt();
    let scale = if norm > 1e-9 { norm * n as f64 } else { 1.0 };

    let mut best_lag = 0_isize;
    let mut best_val = f64::NEG_INFINITY;
    for (idx, c) in prod.iter().enumerate() {
        let lag = if idx <= n / 2 {
            idx as isize
        } else {
            idx as isize - n as isize
        };
        if lag.abs() > max_lag {
            continue;
        }
        let val = c.re / scale;
        if val > best_val {
            best_val = val;
            best_lag = lag;
        }
    }
    (best_lag, best_val.clamp(0.0, 1.0))
}

/// Rewrites `.srt` timestamps using `t' = slope * t + offset_secs`.
#[must_use]
pub fn shift_srt(text: &str, slope: f64, offset_secs: f64) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if let Some((left, right)) = line.split_once("-->") {
            let mut right_parts = right.split_whitespace();
            let right_ts = right_parts.next().unwrap_or("");
            let tail: Vec<&str> = right_parts.collect();
            if let (Some(s), Some(e)) = (parse_srt_ts(left.trim()), parse_srt_ts(right_ts)) {
                let ns = slope.mul_add(s, offset_secs).max(0.0);
                let ne = slope.mul_add(e, offset_secs).max(ns + 0.05);
                out.push_str(&format_srt_ts(ns));
                out.push_str(" --> ");
                out.push_str(&format_srt_ts(ne));
                for t in tail {
                    out.push(' ');
                    out.push_str(t);
                }
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Rewrites `.ass` `Dialogue:` timestamps using `t' = slope * t + offset_secs`.
#[must_use]
pub fn shift_ass(text: &str, slope: f64, offset_secs: f64) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Dialogue:") {
            let parts: Vec<&str> = rest.splitn(4, ',').collect();
            if parts.len() == 4
                && let (Some(s), Some(e)) =
                    (parse_ass_ts(parts[1].trim()), parse_ass_ts(parts[2].trim()))
            {
                let ns = slope.mul_add(s, offset_secs).max(0.0);
                let ne = slope.mul_add(e, offset_secs).max(ns + 0.05);
                out.push_str("Dialogue:");
                out.push_str(parts[0]);
                out.push(',');
                out.push_str(&format_ass_ts(ns));
                out.push(',');
                out.push_str(&format_ass_ts(ne));
                out.push(',');
                out.push_str(parts[3]);
                out.push('\n');
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Extracts up to `max_secs` of 16 kHz mono 16-bit PCM using `ffmpeg`.
///
/// # Errors
/// Fails when `ffmpeg` cannot be launched or exits with an error.
pub async fn extract_pcm_16k(media_source: &str, max_secs: u32) -> anyhow::Result<Vec<i16>> {
    let dur = max_secs.to_string();
    let media_source = media_source.to_owned();
    tokio::task::spawn_blocking(move || {
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-t",
                &dur,
                "-i",
                &media_source,
                "-vn",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .context("launching ffmpeg for audio extraction")?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("ffmpeg audio extraction failed: {}", err.trim());
        }
        let samples = output
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        Ok(samples)
    })
    .await?
}

/// Extracts an embedded subtitle stream as `.srt` text using `ffmpeg`.
///
/// # Errors
/// Fails when `ffmpeg` cannot extract the subtitle stream.
pub async fn extract_subtitle_srt(
    media_source: &str,
    sub_stream_idx: usize,
) -> anyhow::Result<String> {
    let map_arg = format!("0:s:{sub_stream_idx}");
    let media_source = media_source.to_owned();
    tokio::task::spawn_blocking(move || {
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-i",
                &media_source,
                "-map",
                &map_arg,
                "-f",
                "srt",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .context("launching ffmpeg for subtitle extraction")?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("ffmpeg subtitle extraction failed: {}", err.trim());
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    })
    .await?
}

fn mean(xs: &[f32]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    #[expect(clippy::cast_precision_loss, reason = "sample count fits in f64")]
    let len = xs.len() as f64;
    xs.iter().map(|&x| f64::from(x)).sum::<f64>() / len
}

fn variance_sum(xs: &[f32], mu: f64) -> f64 {
    xs.iter()
        .map(|&x| {
            let d = f64::from(x) - mu;
            d * d
        })
        .sum()
}

fn energy(xs: &[f32]) -> f64 {
    xs.iter().map(|&x| f64::from(x) * f64::from(x)).sum()
}

fn parse_srt_ts(raw: &str) -> Option<f64> {
    let normalized = raw.replace(',', ".");
    let mut parts = normalized.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(m.mul_add(60.0, h * 3600.0) + s)
}

fn parse_ass_ts(raw: &str) -> Option<f64> {
    let mut parts = raw.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    Some(m.mul_add(60.0, h * 3600.0) + s)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative timestamp components fit in u64"
)]
fn format_srt_ts(secs: f64) -> String {
    let total_ms = (secs.max(0.0) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let whole_secs = total_ms / 1000;
    let s = whole_secs % 60;
    let m = (whole_secs / 60) % 60;
    let h = whole_secs / 3600;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative timestamp components fit in u64"
)]
fn format_ass_ts(secs: f64) -> String {
    let total_cs = (secs.max(0.0) * 100.0).round() as u64;
    let cs = total_cs % 100;
    let whole_secs = total_cs / 100;
    let s = whole_secs % 60;
    let m = (whole_secs / 60) % 60;
    let h = whole_secs / 3600;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "synthetic test timeline lengths and indices fit in usize/f64"
    )]
    fn synthetic_timeline(total_secs: f64, slope: f64, offset: f64) -> (Vec<f32>, Vec<f32>) {
        let frames = (total_secs / FRAME_SECS) as usize;
        let mut audio = vec![0.0_f32; frames];
        let mut subs = vec![0.0_f32; frames];
        // Place varied dialogue bursts every 4-9 seconds so peaks are unambiguous.
        let mut t = 12.0;
        let mut step = 0_usize;
        loop {
            if t >= total_secs - 20.0 {
                break;
            }
            let dur = ((step % 3) as f64).mul_add(0.6, 1.2);
            let s_start = (t / FRAME_SECS).round() as usize;
            let s_end = ((t + dur) / FRAME_SECS).round() as usize;
            for v in subs
                .iter_mut()
                .take(s_end.min(frames))
                .skip(s_start.min(frames))
            {
                *v = 1.0;
            }
            let at = slope.mul_add(t, offset);
            if at >= 0.0 {
                let a_start = (at / FRAME_SECS).round() as usize;
                let a_end = (dur.mul_add(slope, at) / FRAME_SECS).round() as usize;
                for v in audio
                    .iter_mut()
                    .take(a_end.min(frames))
                    .skip(a_start.min(frames))
                {
                    *v = 1.0;
                }
            }
            t += ((step % 5) as f64).mul_add(1.1, 4.3);
            step += 1;
        }
        (audio, subs)
    }

    #[test]
    #[expect(clippy::expect_used, reason = "test assertion")]
    fn aligns_constant_shifted_timeline() {
        let (audio, subs) = synthetic_timeline(80.0, 1.0, 2.4);
        let fit = align_timelines(&audio, &subs).expect("alignment should succeed");
        assert!((fit.offset_secs - 2.4).abs() < 0.05, "got {fit:?}");
        assert!((fit.slope - 1.0).abs() < 0.01);

        let (audio_neg, subs_neg) = synthetic_timeline(80.0, 1.0, -1.75);
        let fit_neg = align_timelines(&audio_neg, &subs_neg).expect("alignment should succeed");
        assert!(
            (fit_neg.offset_secs - (-1.75)).abs() < 0.05,
            "got {fit_neg:?}"
        );
    }

    #[test]
    #[expect(clippy::expect_used, reason = "test assertion")]
    fn aligns_framerate_drifted_timeline_via_ransac() {
        // 23.976 fps vs 25 fps drift (~0.95904) + 1.5s offset over 300 seconds.
        let true_slope = 23.976 / 25.0;
        let true_offset = 1.5;
        let (audio, subs) = synthetic_timeline(300.0, true_slope, true_offset);
        let fit = align_timelines(&audio, &subs).expect("drift alignment should succeed");
        assert!(
            (fit.slope - true_slope).abs() < 0.005,
            "expected slope ~{true_slope}, got {fit:?}"
        );
        assert!(
            (fit.offset_secs - true_offset).abs() < 0.35,
            "expected offset ~{true_offset}, got {fit:?}"
        );
    }

    #[test]
    fn parses_and_shifts_srt_and_ass_cues() {
        let srt = "1\n00:00:10,000 --> 00:00:12,500\nHello world\n\n";
        let cues = parse_srt_cues(srt);
        assert_eq!(cues.len(), 1);
        assert!((cues[0].start_secs - 10.0).abs() < 1e-6);
        let shifted = shift_srt(srt, 1.0, 1.5);
        assert!(shifted.contains("00:00:11,500 --> 00:00:14,000"));

        let ass = "Dialogue: 0,0:00:10.00,0:00:12.50,Default,,0,0,0,,Hello\n";
        let ass_cues = parse_ass_cues(ass);
        assert_eq!(ass_cues.len(), 1);
        let shifted_ass = shift_ass(ass, 1.0, -2.0);
        assert!(shifted_ass.contains("Dialogue: 0,0:00:08.00,0:00:10.50,Default"));
    }
}
