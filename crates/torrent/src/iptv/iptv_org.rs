//! `iptv-org` public API catalog types and inner-join builder.
//!
//! Fetches and normalizes channel, stream, logo, and country metadata from
//! <https://iptv-org.github.io/api>.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Base URL for the `iptv-org` JSON API.
pub const BASE_URL: &str = "https://iptv-org.github.io/api";

/// Raw channel entry deserialized from `channels.json`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct RawChannel {
    /// Unique channel identifier (e.g. `"BBCOne.uk"`).
    pub id: String,
    /// Human-readable channel name.
    pub name: String,
    /// ISO 3166-1 alpha-2 country code.
    pub country: String,
    /// Category slugs assigned to this channel.
    pub categories: Vec<String>,
    /// Whether the channel is marked NSFW.
    pub is_nsfw: bool,
    /// Optional closure date/reason; non-empty values indicate a closed channel.
    pub closed: Option<String>,
}

/// Raw stream entry deserialized from `streams.json`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct RawStream {
    /// Channel identifier this stream belongs to, if known.
    pub channel: Option<String>,
    /// Optional stream title.
    pub title: Option<String>,
    /// Stream playback URL.
    pub url: String,
    /// Optional quality label (e.g. `"1080p"`).
    pub quality: Option<String>,
    /// Optional HTTP `Referer` header required by the stream.
    pub referrer: Option<String>,
    /// Optional HTTP `User-Agent` header required by the stream.
    pub user_agent: Option<String>,
}

/// Raw logo entry deserialized from `logos.json`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct RawLogo {
    /// Channel identifier this logo belongs to.
    pub channel: String,
    /// Logo image URL.
    pub url: String,
}

/// Raw country entry deserialized from `countries.json`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct RawCountry {
    /// ISO 3166-1 alpha-2 country code.
    pub code: String,
    /// Human-readable country name.
    pub name: String,
}

/// Normalized playable stream attached to a [`JoinedChannel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedStream {
    /// Trimmed stream playback URL.
    pub url: String,
    /// Optional quality label (e.g. `"1080p"`).
    pub quality: Option<String>,
    /// Optional HTTP `Referer` header required by the stream.
    pub referrer: Option<String>,
    /// Optional HTTP `User-Agent` header required by the stream.
    pub user_agent: Option<String>,
}

/// Playable channel produced by joining `channels`, `streams`, `logos`, and `countries`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedChannel {
    /// Unique channel identifier.
    pub id: String,
    /// Human-readable channel name.
    pub name: String,
    /// ISO 3166-1 alpha-2 country code.
    pub country_code: String,
    /// Resolved country name (falls back to `country_code` if unknown).
    pub country_name: String,
    /// Category slugs assigned to this channel.
    pub categories: Vec<String>,
    /// First non-empty logo URL for the channel, if available.
    pub logo: Option<String>,
    /// Deduplicated playable streams in catalog order (primary + fallbacks).
    pub streams: Vec<JoinedStream>,
}

/// Case-insensitive string comparison without heap allocations.
fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// Inner-joins raw `iptv-org` catalog tables into playable [`JoinedChannel`] entries.
///
/// - Drops channels that are closed (`closed` is non-empty) or NSFW when `!include_nsfw`.
/// - Drops streams with missing `channel` or empty `url` (after trimming).
/// - Performs an inner join on `channel.id == stream.channel`, preserving multiple
///   streams per channel in order as fallbacks while deduplicating identical URLs.
/// - Maps `channel.country` to its country name (falling back to `channel.country`)
///   and attaches the first non-empty logo URL for `channel.id`.
/// - Sorts the resulting list deterministically by `name` (case-insensitive) then `id`.
#[must_use]
pub fn join_catalog(
    channels: Vec<RawChannel>,
    streams: Vec<RawStream>,
    logos: Vec<RawLogo>,
    countries: Vec<RawCountry>,
    include_nsfw: bool,
) -> Vec<JoinedChannel> {
    let country_names: HashMap<String, String> = countries
        .into_iter()
        .map(|country| (country.code, country.name))
        .collect();

    let mut logo_urls: HashMap<String, String> = HashMap::new();
    for logo in logos {
        let url = logo.url.trim();
        if !url.is_empty() {
            logo_urls
                .entry(logo.channel)
                .or_insert_with(|| url.to_owned());
        }
    }

    let mut streams_by_channel: HashMap<String, (Vec<JoinedStream>, HashSet<String>)> =
        HashMap::new();
    for stream in streams {
        let Some(channel_id) = stream.channel else {
            continue;
        };
        let url = stream.url.trim();
        if url.is_empty() {
            continue;
        }
        let (list, seen_urls) = streams_by_channel.entry(channel_id).or_default();
        if seen_urls.insert(url.to_owned()) {
            list.push(JoinedStream {
                url: url.to_owned(),
                quality: stream.quality,
                referrer: stream.referrer,
                user_agent: stream.user_agent,
            });
        }
    }

    let mut joined: Vec<JoinedChannel> = Vec::new();
    for channel in channels {
        if channel
            .closed
            .as_deref()
            .is_some_and(|closed| !closed.trim().is_empty())
        {
            continue;
        }
        if channel.is_nsfw && !include_nsfw {
            continue;
        }
        let Some((channel_streams, _)) = streams_by_channel.remove(&channel.id) else {
            continue;
        };
        if channel_streams.is_empty() {
            continue;
        }

        let country_name = country_names
            .get(&channel.country)
            .cloned()
            .unwrap_or_else(|| channel.country.clone());
        let logo = logo_urls.remove(&channel.id);

        joined.push(JoinedChannel {
            id: channel.id,
            name: channel.name,
            country_code: channel.country,
            country_name,
            categories: channel.categories,
            logo,
            streams: channel_streams,
        });
    }

    joined.sort_by(|a, b| cmp_ignore_case(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_channel(id: &str, name: &str, is_nsfw: bool, closed: Option<&str>) -> RawChannel {
        RawChannel {
            id: id.to_owned(),
            name: name.to_owned(),
            country: "US".to_owned(),
            categories: vec!["news".to_owned()],
            is_nsfw,
            closed: closed.map(str::to_owned),
        }
    }

    fn make_stream(channel: Option<&str>, url: &str, quality: Option<&str>) -> RawStream {
        RawStream {
            channel: channel.map(str::to_owned),
            title: None,
            url: url.to_owned(),
            quality: quality.map(str::to_owned),
            referrer: None,
            user_agent: None,
        }
    }

    #[test]
    fn inner_join_drops_channels_without_valid_streams() -> Result<(), String> {
        let channels = vec![
            make_channel("no_streams", "No Streams", false, None),
            make_channel("empty_url", "Empty URL", false, None),
            make_channel("valid", "Valid Channel", false, None),
        ];
        let streams = vec![
            make_stream(Some("empty_url"), "   ", None),
            make_stream(None, "https://example.com/orphan.m3u8", None),
            make_stream(
                Some("valid"),
                "https://example.com/valid.m3u8",
                Some("720p"),
            ),
        ];
        let logos = vec![
            RawLogo {
                channel: "valid".to_owned(),
                url: "   ".to_owned(),
            },
            RawLogo {
                channel: "valid".to_owned(),
                url: "https://example.com/logo1.png".to_owned(),
            },
            RawLogo {
                channel: "valid".to_owned(),
                url: "https://example.com/logo2.png".to_owned(),
            },
        ];
        let countries = vec![RawCountry {
            code: "US".to_owned(),
            name: "United States".to_owned(),
        }];

        let result = join_catalog(channels, streams, logos, countries, false);
        assert_eq!(result.len(), 1);
        let Some(ch) = result.first() else {
            return Err("expected one joined channel".to_owned());
        };
        assert_eq!(ch.id, "valid");
        assert_eq!(ch.country_name, "United States");
        assert_eq!(ch.logo.as_deref(), Some("https://example.com/logo1.png"));
        assert_eq!(ch.streams.len(), 1);
        Ok(())
    }

    #[test]
    fn closed_and_nsfw_filtering() {
        let channels = vec![
            make_channel("closed_ch", "Closed", false, Some("2023-01-01")),
            make_channel("nsfw_ch", "Adult", true, None),
            make_channel("open_ch", "Open", false, None),
        ];
        let streams = vec![
            make_stream(Some("closed_ch"), "https://example.com/1.m3u8", None),
            make_stream(Some("nsfw_ch"), "https://example.com/2.m3u8", None),
            make_stream(Some("open_ch"), "https://example.com/3.m3u8", None),
        ];

        let filtered = join_catalog(
            channels.clone(),
            streams.clone(),
            Vec::new(),
            Vec::new(),
            false,
        );
        let ids_filtered: Vec<&str> = filtered.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids_filtered, vec!["open_ch"]);

        let with_nsfw = join_catalog(channels, streams, Vec::new(), Vec::new(), true);
        let ids_with_nsfw: Vec<&str> = with_nsfw.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids_with_nsfw, vec!["nsfw_ch", "open_ch"]);
    }

    #[test]
    fn multiple_streams_preserved_and_deduplicated_with_deterministic_sort() -> Result<(), String> {
        let channels = vec![
            make_channel("b_id", "beta", false, None),
            make_channel("a_id2", "Alpha", false, None),
            make_channel("a_id1", "alpha", false, None),
        ];
        let streams = vec![
            make_stream(Some("b_id"), "https://example.com/b1.m3u8", Some("1080p")),
            make_stream(Some("b_id"), "https://example.com/b1.m3u8", Some("720p")),
            make_stream(Some("b_id"), "https://example.com/b2.m3u8", Some("480p")),
            make_stream(Some("a_id2"), "https://example.com/a2.m3u8", None),
            make_stream(Some("a_id1"), "https://example.com/a1.m3u8", None),
        ];

        let result = join_catalog(channels, streams, Vec::new(), Vec::new(), false);
        let ids: Vec<&str> = result.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["a_id1", "a_id2", "b_id"]);

        let Some(beta) = result.last() else {
            return Err("expected beta channel".to_owned());
        };
        assert_eq!(beta.country_name, "US");
        let urls: Vec<&str> = beta.streams.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(
            urls,
            vec!["https://example.com/b1.m3u8", "https://example.com/b2.m3u8"]
        );
        Ok(())
    }
}
