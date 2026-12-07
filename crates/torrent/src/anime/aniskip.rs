//! Opening and ending times for anime from `AniSkip` (<https://aniskip.com>,
//! MIT), looked up by `MyAnimeList` id and episode (`D2`).
//!
//! Used after `IntroDB`, which rarely knows anime. The answer fills the same
//! [`Segments`] the player already skips with.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;

use crate::skipdb::Segments;

const API: &str = "https://api.aniskip.com/v2/skip-times";
const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// Longest believable opening.
const MAX_OPENING_SECS: f64 = 240.0;

#[derive(Debug, Deserialize)]
struct Reply {
    #[serde(default)]
    found: bool,
    #[serde(default)]
    results: Vec<Skip>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Skip {
    interval: Interval,
    skip_type: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Interval {
    start_time: f64,
    end_time: f64,
}

/// Reads an `AniSkip` answer: the opening becomes the intro and the ending's
/// start the credits. Nonsense times are dropped.
///
/// # Errors
/// Fails when the body isn't the expected JSON.
pub fn parse(body: &str, now: u64) -> anyhow::Result<Segments> {
    let reply: Reply = serde_json::from_str(body).context("reading AniSkip's answer")?;
    let mut segments = Segments {
        fetched_at: now,
        ..Segments::default()
    };
    if !reply.found {
        return Ok(segments);
    }
    for skip in reply.results {
        let Interval {
            start_time: start,
            end_time: end,
        } = skip.interval;
        match skip.skip_type.as_str() {
            "op" if start >= 0.0 && end > start && end - start <= MAX_OPENING_SECS => {
                segments.intro = Some((start, end));
            }
            "ed" if start > 0.0 && end > start => segments.credits = Some(start),
            _ => {}
        }
    }
    Ok(segments)
}

/// The query for an episode; `episode_length` (seconds, 0 when unknown) lets
/// `AniSkip` drop times submitted against a different cut.
#[must_use]
pub fn query(episode_length: f64) -> Vec<(&'static str, String)> {
    vec![
        ("types[]", "op".to_owned()),
        ("types[]", "ed".to_owned()),
        ("episodeLength", format!("{:.0}", episode_length.max(0.0))),
    ]
}

/// Asks `AniSkip` about episode `episode` of MAL entry `mal_id`.
///
/// # Errors
/// Fails on network errors, an error status (other than "not found") or an
/// unreadable answer.
pub async fn fetch(
    mal_id: u64,
    episode: u32,
    episode_length: f64,
    now: u64,
) -> anyhow::Result<Segments> {
    let response = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(10))
        .build()?
        .get(format!("{API}/{mal_id}/{episode}"))
        .query(&query(episode_length))
        .send()
        .await
        .context("contacting AniSkip")?;
    // Nobody has timed it yet: an answer, not a failure.
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Segments {
            fetched_at: now,
            ..Segments::default()
        });
    }
    parse(&response.error_for_status()?.text().await?, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_opening_and_ending() -> anyhow::Result<()> {
        let body = r#"{"found":true,"results":[
            {"interval":{"startTime":88.5,"endTime":178.5},"skipType":"op","skipId":"a","episodeLength":1420.0},
            {"interval":{"startTime":1290.0,"endTime":1380.0},"skipType":"ed","skipId":"b","episodeLength":1420.0}
        ],"message":"Successfully found skip times","statusCode":200}"#;
        let s = parse(body, 7)?;
        assert_eq!(s.intro, Some((88.5, 178.5)));
        assert_eq!(s.credits, Some(1290.0));
        assert_eq!(s.fetched_at, 7);
        Ok(())
    }

    #[test]
    fn not_found_and_nonsense_give_nothing() -> anyhow::Result<()> {
        let none = parse(
            r#"{"found":false,"results":[],"message":"No episode found","statusCode":404}"#,
            1,
        )?;
        assert_eq!(none.intro, None);
        let silly = parse(
            r#"{"found":true,"results":[{"interval":{"startTime":10.0,"endTime":900.0},"skipType":"op"}]}"#,
            1,
        )?;
        assert_eq!(silly.intro, None);
        Ok(())
    }

    #[test]
    fn query_asks_for_openings_and_endings() {
        let q = query(1420.4);
        assert_eq!(q[0], ("types[]", "op".to_owned()));
        assert_eq!(q[1], ("types[]", "ed".to_owned()));
        assert_eq!(q[2], ("episodeLength", "1420".to_owned()));
    }
}
