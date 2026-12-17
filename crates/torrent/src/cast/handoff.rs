//! Coming back from a phone or TV: when the computer plays again after
//! another device played further, offer to continue from there.

/// Positions closer than this count as the same place: just carry on.
const SAME_PLACE_SECS: f64 = 60.0;

/// What to do when the computer's player starts again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resume {
    /// Carry on here: the other device didn't get further.
    Here,
    /// The other device got further: offer "Continue from phone at …".
    Offer {
        /// Where the other device stopped.
        remote_secs: f64,
    },
}

/// Whether to offer the other device's place when the computer plays again.
///
/// `local_secs` is where the computer is, `remote_secs` where the other
/// device last reported for the same video. A remote position at the end
/// (`duration_secs`, when known) is ignored: it finished there.
#[must_use]
pub fn resume_choice(local_secs: f64, remote_secs: Option<f64>, duration_secs: f64) -> Resume {
    let Some(remote) = remote_secs.filter(|s| s.is_finite() && *s > 0.0) else {
        return Resume::Here;
    };
    let near_end = duration_secs > 0.0 && remote >= duration_secs - SAME_PLACE_SECS;
    if near_end || remote - local_secs < SAME_PLACE_SECS {
        Resume::Here
    } else {
        Resume::Offer {
            remote_secs: remote,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Resume, resume_choice};

    #[test]
    fn offers_when_the_phone_got_further() {
        assert_eq!(
            resume_choice(720.0, Some(1390.0), 2600.0),
            Resume::Offer {
                remote_secs: 1390.0
            }
        );
    }

    #[test]
    fn carries_on_when_close_behind_or_no_report() {
        assert_eq!(resume_choice(720.0, Some(760.0), 2600.0), Resume::Here);
        assert_eq!(resume_choice(720.0, Some(300.0), 2600.0), Resume::Here);
        assert_eq!(resume_choice(720.0, None, 2600.0), Resume::Here);
        assert_eq!(resume_choice(720.0, Some(f64::NAN), 2600.0), Resume::Here);
    }

    #[test]
    fn ignores_a_phone_that_finished_the_video() {
        assert_eq!(resume_choice(720.0, Some(2590.0), 2600.0), Resume::Here);
        // Without a known length, a far-ahead phone is still offered.
        assert_eq!(
            resume_choice(720.0, Some(2590.0), 0.0),
            Resume::Offer {
                remote_secs: 2590.0
            }
        );
    }
}
