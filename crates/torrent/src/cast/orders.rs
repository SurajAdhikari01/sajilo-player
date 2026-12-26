//! Starting and stopping a DLNA TV, one order at a time.
//!
//! A TV busy with the last video refuses the next one, and a stop sent
//! together with a start can arrive after it. So orders wait their turn, a
//! refused one is tried again, and a newer order ends an older one early.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::Mutex;
use tokio::time::sleep;

use super::dlna;

/// How often a busy TV is asked before giving up.
const TRIES: u8 = 6;
/// How long a TV gets between two tries.
const PAUSE: Duration = Duration::from_millis(900);

/// What a TV should play.
#[derive(Debug, Clone)]
pub struct Video {
    /// Where the TV gets it.
    pub url: String,
    /// The name the TV shows.
    pub title: String,
    /// Where the TV gets the subtitles.
    pub subtitles: Option<String>,
    /// Where it starts, in seconds.
    pub start: f64,
}

/// The orders on their way to a TV.
#[derive(Debug, Default)]
pub struct Orders {
    latest: AtomicU64,
    turn: Mutex<()>,
}

impl Orders {
    /// The number of a new order, which replaces those before it.
    pub fn next(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Whether no newer order was given since `order`.
    #[must_use]
    pub fn is_latest(&self, order: u64) -> bool {
        self.latest.load(Ordering::SeqCst) == order
    }

    /// Stops the TV once the order before has let go of it.
    pub async fn stop(&self, control_url: &str) {
        let _turn = self.turn.lock().await;
        if let Err(e) = dlna::stop(control_url).await {
            tracing::info!(error = %e, "stopping a TV");
        }
    }

    /// Gives the TV `video` and starts it. Ends early, without an error, once
    /// a newer order was given.
    ///
    /// # Errors
    /// Fails if the TV can't be reached or keeps refusing.
    pub async fn start(&self, order: u64, control_url: &str, video: &Video) -> anyhow::Result<()> {
        let _turn = self.turn.lock().await;
        self.clear(order, control_url).await;
        for left in (0..TRIES).rev() {
            if !self.is_latest(order) {
                return Ok(());
            }
            let set = dlna::set_av_transport_uri(
                control_url,
                &video.url,
                &video.title,
                video.subtitles.as_deref(),
            );
            match set.await {
                Ok(()) => break,
                Err(e) => refused(e, left)?,
            }
            sleep(PAUSE).await;
        }
        for left in (0..TRIES).rev() {
            if !self.is_latest(order) {
                return Ok(());
            }
            let Err(e) = dlna::play(control_url).await else {
                break;
            };
            // Some start by themselves and refuse to be told so.
            let state = dlna::get_transport_state(control_url).await;
            let state = state.unwrap_or_default();
            if state == "PLAYING" || (left == 0 && state == "TRANSITIONING") {
                break;
            }
            refused(e, left)?;
            sleep(PAUSE).await;
        }
        self.jump(order, control_url, video.start).await;
        Ok(())
    }

    /// Stops what the TV still plays and waits until it has.
    async fn clear(&self, order: u64, control_url: &str) {
        for step in 0..TRIES {
            let state = dlna::get_transport_state(control_url).await;
            let busy = matches!(
                state.as_deref(),
                Ok("PLAYING" | "PAUSED_PLAYBACK" | "TRANSITIONING")
            );
            if !busy || !self.is_latest(order) {
                return;
            }
            if step == 0 {
                let _ = dlna::stop(control_url).await;
            }
            sleep(PAUSE / 2).await;
        }
    }

    /// Jumps to the start point if the TV plays soon. One that needs longer is
    /// asked by the controller, which follows it anyway.
    async fn jump(&self, order: u64, control_url: &str, start: f64) {
        if start <= 1.0 {
            return;
        }
        for _ in 0..5 {
            sleep(Duration::from_millis(400)).await;
            if !self.is_latest(order) {
                return;
            }
            let state = dlna::get_transport_state(control_url).await;
            if state.is_ok_and(|s| s == "PLAYING") {
                if let Err(e) = dlna::seek(control_url, start).await {
                    tracing::info!(error = %e, "the TV can't jump to the saved place yet");
                }
                return;
            }
        }
    }
}

/// Passes on an error that trying again won't help: the last one, or a TV
/// that can't be reached.
fn refused(e: anyhow::Error, tries_left: u8) -> anyhow::Result<()> {
    if tries_left == 0 || e.downcast_ref::<reqwest::Error>().is_some() {
        return Err(e);
    }
    tracing::info!(error = %e, "the TV is busy; asking again");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_order_replaces_the_one_before() {
        let orders = Orders::default();
        let first = orders.next();
        assert!(orders.is_latest(first));
        let second = orders.next();
        assert!(!orders.is_latest(first));
        assert!(orders.is_latest(second));
    }

    #[test]
    fn a_busy_tv_is_asked_again_but_not_for_ever() {
        assert!(refused(anyhow::anyhow!("701"), 3).is_ok());
        assert!(refused(anyhow::anyhow!("701"), 0).is_err());
    }
}
