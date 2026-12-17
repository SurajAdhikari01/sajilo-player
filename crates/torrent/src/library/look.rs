//! How a title looks and sounds in the player, and at what speed it plays.
//!
//! The player's Picture and Sound pages set these. Each title can keep its own
//! look, or follow the default one stored in [`Settings`]. Speed is only ever
//! per title: a show watched at 1.25× doesn't speed up a film.

use serde::{Deserialize, Serialize};

use super::{Settings, VideoFit};
use crate::player::ShaderPreset;

/// Picture and sound choices made in the player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// How the picture fills the player.
    pub fit: VideoFit,
    /// Upscaling and sharpening.
    pub shader: ShaderPreset,
    /// Match the screen's refresh rate.
    pub smooth: bool,
    /// Blend frames as well (only with `smooth`).
    pub blend: bool,
    /// Level loudness: quiet voices up, loud scenes down.
    pub loudness: bool,
}

impl Look {
    /// The default look, as `settings` store it.
    #[must_use]
    pub const fn of(settings: &Settings) -> Self {
        Self {
            fit: settings.video_fit,
            shader: settings.shader_preset,
            smooth: settings.smooth_motion,
            blend: settings.smooth_motion_interpolation,
            loudness: settings.level_loudness,
        }
    }

    /// Makes this the default look.
    pub const fn apply(self, settings: &mut Settings) {
        settings.video_fit = self.fit;
        settings.shader_preset = self.shader;
        settings.smooth_motion = self.smooth;
        settings.smooth_motion_interpolation = self.blend;
        settings.level_loudness = self.loudness;
    }
}

/// The speed worth remembering for a title: `None` for normal speed (or a
/// nonsense value), so titles at 1× store nothing.
#[must_use]
pub fn remembered_speed(speed: f64) -> Option<f64> {
    (speed.is_finite() && speed > 0.0 && (speed - 1.0).abs() >= 0.01).then_some(speed)
}

/// The speed a title starts at: its own, else normal.
#[must_use]
pub fn start_speed(saved: Option<f64>) -> f64 {
    saved.and_then(remembered_speed).unwrap_or(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_round_trips_through_settings() {
        let look = Look {
            fit: VideoFit::Fill,
            shader: ShaderPreset::Sharp,
            smooth: true,
            blend: true,
            loudness: true,
        };
        let mut settings = Settings::default();
        assert_ne!(Look::of(&settings), look);
        look.apply(&mut settings);
        assert_eq!(Look::of(&settings), look);
        assert_eq!(settings.video_fit, VideoFit::Fill);
        assert!(settings.level_loudness);
    }

    #[test]
    fn default_settings_give_the_default_look() {
        assert_eq!(Look::of(&Settings::default()), Look::default());
    }

    #[test]
    fn old_files_without_a_look_load() -> anyhow::Result<()> {
        let look: Look = serde_json::from_str(r#"{"fit":"fill"}"#)?;
        assert_eq!(look.fit, VideoFit::Fill);
        assert_eq!(look.shader, ShaderPreset::Off);
        Ok(())
    }

    #[test]
    fn only_unusual_speeds_are_remembered() {
        assert_eq!(remembered_speed(1.0), None);
        assert_eq!(remembered_speed(1.005), None);
        assert_eq!(remembered_speed(0.0), None);
        assert_eq!(remembered_speed(f64::NAN), None);
        assert_eq!(remembered_speed(1.25), Some(1.25));
        assert_eq!(remembered_speed(0.75), Some(0.75));
    }

    #[test]
    fn titles_start_at_their_own_speed() {
        assert!((start_speed(None) - 1.0).abs() < f64::EPSILON);
        assert!((start_speed(Some(1.5)) - 1.5).abs() < f64::EPSILON);
        assert!((start_speed(Some(-3.0)) - 1.0).abs() < f64::EPSILON);
    }
}
