//! Names whatever holds up the controller, which handles one thing at a time:
//! while it waits, the window hears nothing new.

use std::fmt::{Debug, Write};
use std::time::{Duration, Instant};

/// A step this long is felt as the app not answering.
const SLOW: Duration = Duration::from_millis(400);

/// One thing being handled; says so in the log when it took long.
pub(super) struct Step {
    name: String,
    began: Instant,
}

impl Step {
    /// A step named after an enum's variant, leaving out what it holds: that can
    /// be long, or private.
    pub(super) fn new(what: &impl Debug) -> Self {
        let mut name = Variant(String::new());
        let _stops_after_the_name = write!(name, "{what:?}");
        Self::named(name.0)
    }

    pub(super) fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            began: Instant::now(),
        }
    }
}

/// Awaits part of a step, naming it when that part is what took long.
pub(super) async fn watch<T>(name: &str, part: impl Future<Output = T>) -> T {
    let _step = Step::named(name);
    part.await
}

impl Drop for Step {
    fn drop(&mut self) {
        let took = self.began.elapsed();
        if took >= SLOW {
            tracing::info!(
                step = self.name,
                ms = took.as_millis(),
                "a slow step held up the app"
            );
        }
    }
}

/// Keeps the text up to the first character that isn't part of a name.
struct Variant(String);

impl Write for Variant {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for c in text.chars() {
            if !c.is_alphanumeric() {
                return Err(std::fmt::Error);
            }
            self.0.push(c);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Step;
    use crate::controller::Command;

    #[test]
    fn a_step_is_named_without_what_it_holds() {
        assert_eq!(Step::new(&Command::StopPlayback).name, "StopPlayback");
        let add = Command::Add("magnet:secret".to_owned());
        assert_eq!(Step::new(&add).name, "Add");
        let volume = Command::SetVolume {
            volume: 1.0,
            muted: false,
        };
        assert_eq!(Step::new(&volume).name, "SetVolume");
    }
}
