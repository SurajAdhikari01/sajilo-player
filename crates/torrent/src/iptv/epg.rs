//! What is on: the XMLTV guide that comes with a playlist, or one the viewer
//! chose. Guides can hold weeks of thousands of channels, so only the channels
//! the viewer has are kept, for about two days.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read as _};
use std::path::Path;

use anyhow::Context as _;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};

use super::Channel;

/// Largest guide fetched, as sent (often compressed).
pub const MAX_GUIDE_BYTES: usize = 64 * 1024 * 1024;

/// Largest guide read once unpacked.
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;

/// How long a guide stays fresh.
pub const GUIDE_TTL_SECS: u64 = 6 * 3600;

/// How far back and ahead programmes are kept.
const KEEP_PAST_SECS: u64 = 3 * 3600;
const KEEP_AHEAD_SECS: u64 = 48 * 3600;

/// Longest description kept, in characters.
const MAX_ABOUT: usize = 400;

/// One programme on a channel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Programme {
    /// Unix time it starts.
    pub start: u64,
    /// Unix time it ends.
    pub stop: u64,
    /// Its name.
    pub title: String,
    /// The episode's name, or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub episode: String,
    /// What it is about, or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
}

/// Programmes of the viewer's channels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Guide {
    /// Unix time it was fetched.
    pub fetched_at: u64,
    /// The addresses it was read from.
    pub from: Vec<String>,
    /// Programmes by channel id, in order of time.
    pub channels: BTreeMap<String, Vec<Programme>>,
}

impl Guide {
    /// Whether it still covers `now` and came from the same addresses.
    #[must_use]
    pub fn fresh(&self, from: &[String], now: u64) -> bool {
        self.from == from && now.saturating_sub(self.fetched_at) < GUIDE_TTL_SECS
    }

    /// What is on `channel` at `now`, and what follows it.
    #[must_use]
    pub fn now_next(&self, channel: &str, now: u64) -> (Option<&Programme>, Option<&Programme>) {
        let programmes = self.channels.get(channel).map_or(&[][..], Vec::as_slice);
        let next = programmes.partition_point(|p| p.start <= now);
        let on = next
            .checked_sub(1)
            .and_then(|i| programmes.get(i))
            .filter(|p| p.stop > now);
        (on, programmes.get(next))
    }

    /// Adds `more`, for channels this one says nothing about.
    fn fill(&mut self, more: BTreeMap<String, Vec<Programme>>) {
        for (id, programmes) in more {
            self.channels.entry(id).or_insert(programmes);
        }
    }

    /// Reads a saved guide; empty when there is none.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Saves it.
    ///
    /// # Errors
    /// Fails when the file can't be written.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::library::write_atomically(path, &serde_json::to_vec(self)?)
    }
}

/// Fetches the guides at `from` and keeps what they say about `channels`.
/// Returns what went wrong for each address that failed.
///
/// `typed` is what the viewer entered: the guide's address and the playlists'.
/// A guide from the same place may be at home; any other may not.
pub async fn fetch(
    from: &[String],
    typed: &[String],
    channels: &[Channel],
    now: u64,
) -> (Guide, Vec<(String, String)>) {
    let mut guide = Guide {
        fetched_at: now,
        from: from.to_vec(),
        channels: BTreeMap::new(),
    };
    let wanted = std::sync::Arc::new(Wanted::new(channels));
    let mut failures = Vec::new();
    for address in from {
        let read = async {
            let local = !address.starts_with("http://") && !address.starts_with("https://");
            let bytes = if local {
                // A playlist can't name files on this computer.
                anyhow::ensure!(typed.contains(address), "not a web address");
                tokio::fs::read(address)
                    .await
                    .with_context(|| format!("reading {address}"))?
            } else {
                let trusted = typed.iter().any(|t| same_host(t, address));
                super::fetch_bytes_guarded(address, MAX_GUIDE_BYTES, trusted).await?
            };
            let wanted = std::sync::Arc::clone(&wanted);
            tokio::task::spawn_blocking(move || read_guide(&bytes, &wanted, now)).await?
        };
        match read.await {
            Ok(found) => guide.fill(found),
            Err(e) => failures.push((address.clone(), format!("{e:#}"))),
        }
    }
    (guide, failures)
}

fn same_host(a: &str, b: &str) -> bool {
    let host = |url: &str| {
        reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
    };
    host(a).is_some_and(|h| host(b) == Some(h))
}

/// The channels a guide is read for, by what it may call them.
struct Wanted {
    by_id: HashMap<String, Vec<String>>,
    by_name: HashMap<String, Vec<String>>,
}

impl Wanted {
    fn new(channels: &[Channel]) -> Self {
        let mut wanted = Self {
            by_id: HashMap::new(),
            by_name: HashMap::new(),
        };
        for channel in channels {
            wanted
                .by_id
                .entry(plain_id(&channel.id))
                .or_default()
                .push(channel.id.clone());
            wanted
                .by_name
                .entry(plain_name(&channel.name))
                .or_default()
                .push(channel.id.clone());
        }
        wanted
    }
}

/// `BBCOne.uk@SD` and `bbcone.uk` are the same channel.
fn plain_id(id: &str) -> String {
    id.split('@')
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
}

/// `BBC One HD` and `bbc one` are the same channel.
fn plain_name(name: &str) -> String {
    let words: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !matches!(*w, "hd" | "fhd" | "uhd" | "sd" | "4k"))
        .map(str::to_owned)
        .collect();
    words.join(" ")
}

fn read_guide(
    bytes: &[u8],
    wanted: &Wanted,
    now: u64,
) -> anyhow::Result<BTreeMap<String, Vec<Programme>>> {
    // Guides are usually sent as `.xml.gz`.
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let unpacked = flate2::read::MultiGzDecoder::new(bytes).take(MAX_UNPACKED_BYTES);
        parse(BufReader::new(unpacked), wanted, now)
    } else {
        parse(bytes, wanted, now)
    }
}

/// A `<programme>` being read, and the channels it is on.
struct Open {
    programme: Programme,
    channels: Vec<String>,
}

fn parse(
    from: impl BufRead,
    wanted: &Wanted,
    now: u64,
) -> anyhow::Result<BTreeMap<String, Vec<Programme>>> {
    let mut reader = quick_xml::Reader::from_reader(from);
    let mut buffer = Vec::new();
    let mut out: BTreeMap<String, Vec<Programme>> = BTreeMap::new();
    // The guide's own channel ids, told apart by name where the ids differ.
    let mut named: HashMap<String, Vec<String>> = HashMap::new();
    let mut channel: Option<String> = None;
    let mut open: Option<Open> = None;
    let mut text = String::new();
    let mut saw_guide = false;
    loop {
        buffer.clear();
        match reader
            .read_event_into(&mut buffer)
            .context("reading the guide")?
        {
            Event::Start(tag) => {
                text.clear();
                match tag.local_name().as_ref() {
                    b"tv" => saw_guide = true,
                    b"channel" => channel = attr(&tag, "id"),
                    b"programme" => open = start(&tag, wanted, &named, now),
                    _ => {}
                }
            }
            Event::Text(part) if open.is_some() || channel.is_some() => {
                text.push_str(&String::from_utf8_lossy(&part));
            }
            Event::CData(part) if open.is_some() || channel.is_some() => {
                text.push_str(&String::from_utf8_lossy(&part));
            }
            Event::GeneralRef(entity) if open.is_some() || channel.is_some() => {
                if let Ok(Some(c)) = entity.resolve_char_ref() {
                    text.push(c);
                } else if let Some(s) = entity
                    .decode()
                    .ok()
                    .and_then(|name| quick_xml::escape::resolve_predefined_entity(&name))
                {
                    text.push_str(s);
                }
            }
            Event::End(tag) => match tag.local_name().as_ref() {
                b"display-name" => {
                    if let Some(id) = &channel
                        && let Some(ours) = wanted.by_name.get(&plain_name(&text))
                    {
                        named.entry(id.clone()).or_insert_with(|| ours.clone());
                    }
                }
                b"channel" => channel = None,
                b"programme" => {
                    if let Some(open) = open.take().filter(|o| !o.programme.title.is_empty()) {
                        for id in open.channels {
                            out.entry(id).or_default().push(open.programme.clone());
                        }
                    }
                }
                field => {
                    if let Some(open) = &mut open {
                        set_field(&mut open.programme, field, &text);
                    }
                }
            },
            Event::Eof => break,
            _ => {}
        }
    }
    anyhow::ensure!(saw_guide, "it isn't a TV guide in XMLTV form");
    for programmes in out.values_mut() {
        tidy(programmes);
    }
    Ok(out)
}

/// A programme on one of the viewer's channels, near enough to now.
fn start(
    tag: &BytesStart<'_>,
    wanted: &Wanted,
    named: &HashMap<String, Vec<String>>,
    now: u64,
) -> Option<Open> {
    let id = attr(tag, "channel")?;
    let channels = wanted
        .by_id
        .get(&plain_id(&id))
        .or_else(|| named.get(&id))?
        .clone();
    let start = attr(tag, "start").as_deref().and_then(time)?;
    // A few guides leave out the end: the next programme gives it.
    let stop = attr(tag, "stop").as_deref().and_then(time).unwrap_or(0);
    let near = start < now + KEEP_AHEAD_SECS
        && (stop == 0 && start + 24 * 3600 > now || stop + KEEP_PAST_SECS > now);
    near.then(|| Open {
        programme: Programme {
            start,
            stop,
            ..Programme::default()
        },
        channels,
    })
}

/// Keeps the first of each: guides repeat a field in other languages.
fn set_field(programme: &mut Programme, field: &[u8], text: &str) {
    let into = match field {
        b"title" => &mut programme.title,
        b"sub-title" => &mut programme.episode,
        b"desc" => &mut programme.about,
        _ => return,
    };
    if into.is_empty() {
        *into = text.trim().chars().take(MAX_ABOUT).collect();
    }
}

/// In order, each ending no later than the next begins.
fn tidy(programmes: &mut Vec<Programme>) {
    programmes.sort_by_key(|p| p.start);
    programmes.dedup_by_key(|p| p.start);
    let starts: Vec<u64> = programmes.iter().skip(1).map(|p| p.start).collect();
    for (i, programme) in programmes.iter_mut().enumerate() {
        let next = starts.get(i).copied();
        programme.stop = match (programme.stop, next) {
            (0, Some(next)) => next,
            (0, None) => programme.start + 3600,
            (stop, Some(next)) => stop.min(next),
            (stop, None) => stop,
        };
    }
    programmes.retain(|p| p.stop > p.start);
}

/// Reads `20260101183000 +0100`; the seconds and the zone may be missing.
fn time(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .find(|c: char| !c.is_ascii_digit())
        .map_or(text, |end| &text[..end]);
    let part = |from: usize, to: usize| -> Option<i8> { digits.get(from..to)?.parse().ok() };
    let civil = jiff::civil::DateTime::new(
        digits.get(0..4)?.parse().ok()?,
        part(4, 6)?,
        part(6, 8)?,
        part(8, 10)?,
        part(10, 12)?,
        part(12, 14).unwrap_or(0),
        0,
    )
    .ok()?;
    let utc = civil
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_second();
    let zone = text[digits.len()..].trim().replace(':', "");
    let offset = match zone.split_at_checked(1) {
        Some((sign @ ("+" | "-"), hhmm)) => {
            let hours: i64 = hhmm.get(0..2)?.parse().ok()?;
            let minutes: i64 = hhmm.get(2..4)?.parse().ok()?;
            let secs = hours * 3600 + minutes * 60;
            if sign == "-" { -secs } else { secs }
        }
        _ => 0,
    };
    u64::try_from(utc - offset).ok()
}

fn attr(tag: &BytesStart<'_>, key: &str) -> Option<String> {
    tag.attributes().filter_map(Result::ok).find_map(|a| {
        (a.key.local_name().as_ref() == key.as_bytes()).then(|| {
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_or_else(
                    |_| String::from_utf8_lossy(&a.value).into_owned(),
                    std::borrow::Cow::into_owned,
                )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    /// 2026-01-01 18:30:00 UTC.
    const NOW: u64 = 1_767_292_200;

    const GUIDE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<tv generator-info-name="test">
  <channel id="one.example"><display-name lang="en">Channel One</display-name></channel>
  <channel id="77"><display-name>Second Channel</display-name></channel>
  <channel id="other"><display-name>Not Mine</display-name></channel>
  <programme start="20260101190000 +0000" stop="20260101200000 +0000" channel="one.example">
    <title lang="en">Cats &amp; Dogs</title><title lang="de">Katzen</title>
    <sub-title>The Bath</sub-title><desc>They get wet.</desc>
  </programme>
  <programme start="20260101190000 +0100" stop="20260101200000 +0100" channel="one.example">
    <title>News</title>
  </programme>
  <programme start="202601011800" channel="77"><title>Film</title></programme>
  <programme start="20260101183000 +0000" channel="other"><title>Hidden</title></programme>
  <programme start="20250101183000 +0000" stop="20250101190000 +0000" channel="77"><title>Old</title></programme>
</tv>"#;

    fn channels() -> Vec<Channel> {
        [
            ("One.example@HD", "Something"),
            ("m3u:second", "Second Channel HD"),
        ]
        .into_iter()
        .map(|(id, name)| Channel {
            id: id.to_owned(),
            name: name.to_owned(),
            ..Channel::default()
        })
        .collect()
    }

    fn guide(bytes: &[u8]) -> anyhow::Result<Guide> {
        Ok(Guide {
            channels: read_guide(bytes, &Wanted::new(&channels()), NOW)?,
            ..Guide::default()
        })
    }

    #[test]
    fn reads_times_in_any_zone() {
        assert_eq!(time("20260101183000 +0000"), Some(NOW));
        assert_eq!(time("20260101193000 +0100"), Some(NOW));
        assert_eq!(time("20260101130000 -05:30"), Some(NOW));
        assert_eq!(time("202601011830"), Some(NOW));
        assert_eq!(time("20260101183000Z"), Some(NOW));
        assert_eq!(time("2026"), None);
        assert_eq!(time("tomorrow"), None);
    }

    #[test]
    fn keeps_only_the_viewers_channels_near_now() -> anyhow::Result<()> {
        let guide = guide(GUIDE.as_bytes())?;
        assert_eq!(guide.channels.len(), 2);
        let (on, next) = guide.now_next("One.example@HD", NOW);
        assert_eq!(on.map(|p| p.title.as_str()), Some("News"));
        let next = next.context("something follows")?;
        assert_eq!(next.title, "Cats & Dogs");
        assert_eq!(next.episode, "The Bath");
        assert_eq!(next.about, "They get wet.");
        // Matched by its name; its end is missing, so an hour is assumed.
        let film = &guide.channels["m3u:second"];
        assert_eq!(film.len(), 1);
        assert_eq!(film[0].stop - film[0].start, 3600);
        assert_eq!(guide.now_next("unknown", NOW), (None, None));
        Ok(())
    }

    #[test]
    fn reads_a_packed_guide_and_refuses_anything_else() -> anyhow::Result<()> {
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        packed.write_all(GUIDE.as_bytes())?;
        assert_eq!(guide(&packed.finish()?)?, guide(GUIDE.as_bytes())?);
        assert!(guide(b"<html><body>Sign in</body></html>").is_err());
        Ok(())
    }

    #[test]
    fn programmes_never_overlap() {
        let at = |start, stop| Programme {
            start,
            stop,
            ..Programme::default()
        };
        let mut programmes = vec![at(200, 300), at(100, 250), at(200, 260), at(300, 0)];
        tidy(&mut programmes);
        assert_eq!(programmes, [at(100, 200), at(200, 300), at(300, 3900)]);
    }
}
