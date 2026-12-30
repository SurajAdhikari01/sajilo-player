//! Stremio add-ons: the protocol types, the client and the installed list.
//!
//! An add-on is a web service the viewer installs by its manifest URL. Sajilo
//! speaks the standard Stremio add-on protocol, so existing add-ons work as they
//! are:
//!
//! | Request | Answer |
//! |---|---|
//! | `GET {base}/manifest.json` | [`Manifest`] |
//! | `GET {base}/catalog/{type}/{id}[/{extra}].json` | `{ metas: [MetaPreview] }` |
//! | `GET {base}/meta/{type}/{id}.json` | `{ meta: Meta }` |
//! | `GET {base}/stream/{type}/{video id}.json` | `{ streams: [Stream] }` |
//! | `GET {base}/subtitles/{type}/{id}[/{extra}].json` | `{ subtitles: [Subtitle] }` |
//!
//! Video ids are `tt1234567` for a film and `tt1234567:1:2` for season 1,
//! episode 2. Add-ons run elsewhere; Sajilo only sends them GET requests, through
//! the same network guard, timeout and size limit as indexers. None are installed
//! by default.
//!
//! Parsing is lenient: unknown fields are ignored and missing ones take defaults,
//! because add-ons in the wild differ in what they fill in. A `null` counts as
//! missing (see [`from_json`]), as it does in Stremio's own client.

pub mod client;
pub mod store;

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

/// What an add-on says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Manifest {
    /// Unique id, e.g. `org.example.addon`.
    pub id: String,
    /// Version, e.g. `1.2.0`.
    pub version: String,
    /// Name shown to the viewer.
    pub name: String,
    /// What it does.
    pub description: String,
    /// Logo image URL.
    pub logo: Option<String>,
    /// Content types it handles, e.g. `movie`, `series`.
    pub types: Vec<String>,
    /// Resources it serves; entries may be names or objects.
    #[serde(deserialize_with = "resources")]
    pub resources: Vec<Resource>,
    /// Id prefixes it handles (e.g. `tt`); empty for any.
    pub id_prefixes: Option<Vec<String>>,
    /// Catalogs it offers.
    pub catalogs: Vec<Catalog>,
    /// Hints about the add-on.
    pub behavior_hints: ManifestHints,
}

/// Hints in a manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the protocol's independent behaviorHints flags"
)]
pub struct ManifestHints {
    /// Its content is for adults.
    pub adult: bool,
    /// It returns peer-to-peer (torrent) streams.
    pub p2p: bool,
    /// It has a `/configure` page.
    pub configurable: bool,
    /// It can't be used until configured.
    pub configuration_required: bool,
}

/// One resource an add-on serves, with the types and id prefixes it limits itself to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Resource {
    /// `catalog`, `meta`, `stream`, `subtitles` or another name.
    pub name: String,
    /// Types for this resource; `None` means the manifest's types.
    pub types: Option<Vec<String>>,
    /// Id prefixes for this resource; `None` means the manifest's.
    pub id_prefixes: Option<Vec<String>>,
}

/// Reads `resources`, where each entry is `"stream"` or `{ "name": "stream", … }`.
fn resources<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Resource>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Entry {
        Name(String),
        Full(Resource),
        Other(serde::de::IgnoredAny),
    }
    let entries = Option::<Vec<Entry>>::deserialize(deserializer)?.unwrap_or_default();
    Ok(entries
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Name(name) => Some(Resource {
                name,
                ..Resource::default()
            }),
            Entry::Full(resource) => Some(resource),
            Entry::Other(_) => None,
        })
        .filter(|r| !r.name.trim().is_empty())
        .collect())
}

/// A catalog an add-on offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    /// Content type, e.g. `movie`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Catalog id.
    pub id: String,
    /// Name shown to the viewer.
    pub name: String,
    /// Extra parameters it accepts, such as `search`, `skip` or `genre`.
    pub extra: Vec<Extra>,
    /// Older manifests list supported extras by name here.
    #[serde(rename = "extraSupported")]
    pub extra_supported: Vec<String>,
    /// Older manifests list required extras by name here.
    #[serde(rename = "extraRequired")]
    pub extra_required: Vec<String>,
}

impl Catalog {
    /// Whether it takes the extra `name` (e.g. `search`).
    #[must_use]
    pub fn supports_extra(&self, name: &str) -> bool {
        self.extra.iter().any(|e| e.name == name) || self.extra_supported.iter().any(|e| e == name)
    }

    /// Whether it needs the extra `name` to answer.
    #[must_use]
    pub fn requires_extra(&self, name: &str) -> bool {
        self.extra.iter().any(|e| e.name == name && e.is_required)
            || self.extra_required.iter().any(|e| e == name)
    }

    /// Whether it can be shown without any extra (a plain browsing row).
    #[must_use]
    pub fn browsable(&self) -> bool {
        !self.extra.iter().any(|e| e.is_required) && self.extra_required.is_empty()
    }
}

/// An extra catalog parameter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Extra {
    /// Its name, e.g. `search`.
    pub name: String,
    /// Must be given.
    pub is_required: bool,
    /// Allowed values, e.g. genres.
    pub options: Vec<String>,
}

/// A title in a catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MetaPreview {
    /// Title id, e.g. `tt1234567`.
    pub id: String,
    /// `movie`, `series`, …
    #[serde(rename = "type")]
    pub kind: String,
    /// Name.
    pub name: String,
    /// Poster image URL.
    pub poster: Option<String>,
    /// Short description.
    pub description: Option<String>,
    /// Year or range, e.g. `2019` or `2019-2022`.
    pub release_info: Option<String>,
    /// `IMDb` rating out of 10, as the add-on wrote it (`"7.4"` or `7.4`).
    #[serde(deserialize_with = "text_or_number")]
    pub imdb_rating: Option<String>,
    /// Genre names.
    pub genres: Vec<String>,
}

/// A value add-ons write as text or as a number, kept as text.
fn text_or_number<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(text) => Some(text),
        serde_json::Value::Number(number) => Some(number.to_string()),
        _ => None,
    })
}

/// A rating out of 10 in tenths (7.4 → 74), when it is one.
#[must_use]
pub fn rating_tenths(text: &str) -> Option<u8> {
    let rating: f32 = text.trim().parse().ok()?;
    (rating > 0.0 && rating <= 10.0).then(|| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked to be within 0–10"
        )]
        let tenths = (rating * 10.0).round() as u8;
        tenths
    })
}

/// Full details of a title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Meta {
    /// Title id.
    pub id: String,
    /// `movie`, `series`, …
    #[serde(rename = "type")]
    pub kind: String,
    /// Name.
    pub name: String,
    /// Poster image URL.
    pub poster: Option<String>,
    /// Background image URL.
    pub background: Option<String>,
    /// The title drawn as its logo, an image URL.
    pub logo: Option<String>,
    /// Description.
    pub description: Option<String>,
    /// Year or range.
    pub release_info: Option<String>,
    /// The `IMDb` id, when the add-on gives it separately.
    pub imdb_id: Option<String>,
    /// `IMDb` rating out of 10, as the add-on wrote it.
    #[serde(deserialize_with = "text_or_number")]
    pub imdb_rating: Option<String>,
    /// Length, as the add-on wrote it: `136 min`.
    #[serde(deserialize_with = "text_or_number")]
    pub runtime: Option<String>,
    /// Episodes (series) or parts.
    pub videos: Vec<Video>,
    /// Genre names.
    pub genres: Vec<String>,
}

/// One episode or part of a title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, from = "VideoAnswer")]
pub struct Video {
    /// Video id, e.g. `tt1234567:1:2`.
    pub id: String,
    /// Episode title.
    pub title: String,
    /// Season number.
    pub season: Option<u32>,
    /// Episode number.
    pub episode: Option<u32>,
    /// Release date (ISO 8601).
    pub released: Option<String>,
    /// Still image URL.
    pub thumbnail: Option<String>,
    /// Episode description.
    pub overview: Option<String>,
}

/// A [`Video`] as add-ons write it. Some call the title `name` and the episode
/// `number`, and some send both spellings, which a serde alias would refuse.
#[derive(Default, Deserialize)]
#[serde(default)]
struct VideoAnswer {
    id: String,
    title: Option<String>,
    name: Option<String>,
    season: Option<u32>,
    episode: Option<u32>,
    number: Option<u32>,
    released: Option<String>,
    thumbnail: Option<String>,
    overview: Option<String>,
}

impl From<VideoAnswer> for Video {
    fn from(v: VideoAnswer) -> Self {
        Self {
            id: v.id,
            title: v
                .title
                .filter(|t| !t.is_empty())
                .or(v.name)
                .unwrap_or_default(),
            season: v.season,
            episode: v.episode.or(v.number),
            released: v.released,
            thumbnail: v.thumbnail,
            overview: v.overview,
        }
    }
}

/// One way to watch a video.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", from = "StreamParts")]
pub struct Stream {
    /// A direct HTTP(S) URL.
    pub url: Option<String>,
    /// A BitTorrent info hash.
    pub info_hash: Option<String>,
    /// Which file of the torrent, when it has several.
    pub file_idx: Option<usize>,
    /// Where to find peers: `tracker:<url>` or `dht:<hash>`.
    pub sources: Vec<String>,
    /// A page to open in the browser instead.
    pub external_url: Option<String>,
    /// Short label, often the add-on and quality.
    pub name: Option<String>,
    /// Longer description (older add-ons put it in `title`).
    pub description: Option<String>,
    /// Hints such as the file name and size.
    pub behavior_hints: StreamHints,
}

/// A [`Stream`] as add-ons write it: some send `title`, some `description`, and
/// some both, which a serde alias would refuse.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StreamParts {
    url: Option<String>,
    info_hash: Option<String>,
    file_idx: Option<usize>,
    sources: Vec<String>,
    external_url: Option<String>,
    name: Option<String>,
    title: Option<String>,
    description: Option<String>,
    behavior_hints: StreamHints,
}

impl From<StreamParts> for Stream {
    fn from(s: StreamParts) -> Self {
        Self {
            url: s.url,
            info_hash: s.info_hash,
            file_idx: s.file_idx,
            sources: s.sources,
            external_url: s.external_url,
            name: s.name,
            description: s.description.filter(|d| !d.is_empty()).or(s.title),
            behavior_hints: s.behavior_hints,
        }
    }
}

/// URLs can carry account tokens, so they stay out of debug output.
impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("url", &self.url.as_ref().map(|_| "<hidden>"))
            .field("info_hash", &self.info_hash)
            .field("file_idx", &self.file_idx)
            .field("sources", &self.sources.len())
            .field("name", &self.name)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// Hints on a stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StreamHints {
    /// Streams from the same source share a group, for picking the next episode.
    pub binge_group: Option<String>,
    /// The file's name.
    pub filename: Option<String>,
    /// The file's size in bytes.
    pub video_size: Option<u64>,
    /// It needs a player that isn't a web browser (fine for mpv).
    pub not_web_ready: bool,
}

impl Stream {
    /// The trackers named in `sources` (`tracker:` entries).
    #[must_use]
    pub fn trackers(&self) -> Vec<String> {
        self.sources
            .iter()
            .filter_map(|s| s.strip_prefix("tracker:"))
            .filter(|t| {
                ["http://", "https://", "udp://"]
                    .iter()
                    .any(|scheme| t.starts_with(scheme))
            })
            .map(str::to_owned)
            .collect()
    }
}

/// A subtitle file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Subtitle {
    /// Id.
    pub id: String,
    /// Where to download it.
    pub url: String,
    /// Language code, e.g. `eng`.
    pub lang: String,
}

/// The answer to a catalog request.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CatalogAnswer {
    /// Titles.
    pub metas: Vec<MetaPreview>,
}

/// The answer to a meta request.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MetaAnswer {
    /// The title, when found.
    pub meta: Option<Meta>,
}

/// The answer to a stream request.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StreamAnswer {
    /// Ways to watch.
    pub streams: Vec<Stream>,
}

/// The answer to a subtitles request.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SubtitlesAnswer {
    /// Subtitle files.
    pub subtitles: Vec<Subtitle>,
}

impl Manifest {
    /// Whether it serves `resource` for `kind` (e.g. `movie`) and title `id`.
    #[must_use]
    pub fn supports(&self, resource: &str, kind: &str, id: &str) -> bool {
        self.resources.iter().any(|r| {
            r.name == resource
                && r.types
                    .as_ref()
                    .unwrap_or(&self.types)
                    .iter()
                    .any(|t| t == kind)
                && r.id_prefixes
                    .as_ref()
                    .or(self.id_prefixes.as_ref())
                    .is_none_or(|prefixes| {
                        prefixes.is_empty() || prefixes.iter().any(|p| id.starts_with(p.as_str()))
                    })
        })
    }

    /// Names of the resources it serves.
    #[must_use]
    pub fn resource_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for resource in &self.resources {
            if !names.contains(&resource.name) {
                names.push(resource.name.clone());
            }
        }
        names
    }

    /// What's wrong with it, if anything.
    ///
    /// # Errors
    /// Explains a missing id, name or version, or an empty resource list.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("the manifest has no id".to_owned());
        }
        if self.name.trim().is_empty() {
            return Err("the manifest has no name".to_owned());
        }
        if self.version.trim().is_empty() {
            return Err("the manifest has no version".to_owned());
        }
        if self.resources.is_empty() {
            return Err("the add-on doesn't serve any resources".to_owned());
        }
        Ok(())
    }
}

/// Reads add-on JSON, treating every `null` as if the field were absent.
///
/// Add-ons and Stremio's API send `"logo": null`, `"description": null` and
/// `[..., null]` freely; with `#[serde(default)]` on every type, dropping them
/// first means one stray `null` no longer rejects the whole answer.
///
/// # Errors
/// Fails when the text isn't JSON or doesn't fit `T` even without its nulls.
pub fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    drop_nulls(&mut value);
    serde_json::from_value(value)
}

/// As [`from_json`], for JSON already read into a value.
///
/// # Errors
/// Fails when the value doesn't fit `T` even without its nulls.
pub fn from_value<T: serde::de::DeserializeOwned>(
    mut value: serde_json::Value,
) -> serde_json::Result<T> {
    drop_nulls(&mut value);
    serde_json::from_value(value)
}

fn drop_nulls(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(drop_nulls);
        }
        serde_json::Value::Array(items) => {
            items.retain(|v| !v.is_null());
            items.iter_mut().for_each(drop_nulls);
        }
        _ => {}
    }
}

/// The manifest URL for what the viewer pasted: `stremio://` becomes `https://`,
/// and a base URL gets `/manifest.json`.
///
/// # Errors
/// Fails when it isn't an http(s) or stremio URL.
pub fn manifest_url(pasted: &str) -> Result<String, String> {
    let pasted = pasted.trim();
    let url = if let Some(rest) = pasted.strip_prefix("stremio://") {
        format!("https://{rest}")
    } else if pasted.starts_with("http://") || pasted.starts_with("https://") {
        pasted.to_owned()
    } else {
        return Err("paste an add-on URL starting with https:// or stremio://".to_owned());
    };
    let url = url.trim_end_matches('/');
    let url = if url.ends_with("/manifest.json") {
        url.to_owned()
    } else {
        format!("{url}/manifest.json")
    };
    reqwest::Url::parse(&url)
        .map(|u| u.to_string())
        .map_err(|e| format!("that URL isn't valid ({e})"))
}

/// The manifest URL to put in a link for someone else, if it's safe to.
///
/// `None` when it could carry the viewer's settings or keys: only
/// `https://host/manifest.json` passes, with nothing else in the path, no query
/// or user part, and nothing on a private network.
#[must_use]
pub fn shareable_url(manifest_url: &str, allow_local: bool) -> Option<String> {
    if allow_local {
        return None;
    }
    let url = reqwest::Url::parse(manifest_url).ok()?;
    let plain = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/manifest.json";
    plain.then(|| url.to_string())
}

/// The base URL requests are made under: the manifest URL without `/manifest.json`.
#[must_use]
pub fn base_url(manifest_url: &str) -> String {
    manifest_url
        .trim_end_matches('/')
        .trim_end_matches("/manifest.json")
        .to_owned()
}

/// Percent-encodes a path segment or extra value like JavaScript's
/// `encodeURIComponent`, as add-ons expect.
#[must_use]
pub fn encode_component(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The path of a resource request: `/{resource}/{type}/{id}[/{extra}].json`, with
/// extras written `name=value&name=value`.
#[must_use]
pub fn resource_path(resource: &str, kind: &str, id: &str, extra: &[(&str, &str)]) -> String {
    let mut path = format!(
        "/{}/{}/{}",
        encode_component(resource),
        encode_component(kind),
        encode_component(id)
    );
    if !extra.is_empty() {
        let pairs: Vec<String> = extra
            .iter()
            .map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v)))
            .collect();
        path.push('/');
        path.push_str(&pairs.join("&"));
    }
    path.push_str(".json");
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_spellings_of_a_field_at_once_are_fine() -> anyhow::Result<()> {
        let meta: MetaAnswer = from_json(
            r#"{"meta": {"id": "tt1", "type": "series", "name": "X", "videos": [
                {"id": "tt1:1:2", "name": "Two", "season": 1, "number": 2, "episode": 2},
                {"id": "tt1:1:3", "title": "Three", "name": "3", "season": 1, "number": 3}]}}"#,
        )?;
        let videos = meta.meta.unwrap_or_default().videos;
        assert_eq!(
            (videos[0].title.as_str(), videos[0].episode),
            ("Two", Some(2))
        );
        assert_eq!(
            (videos[1].title.as_str(), videos[1].episode),
            ("Three", Some(3))
        );
        let streams: StreamAnswer = from_json(
            r#"{"streams": [{"title": "old", "description": "new"}, {"title": "only"}]}"#,
        )?;
        assert_eq!(streams.streams[0].description.as_deref(), Some("new"));
        assert_eq!(streams.streams[1].description.as_deref(), Some("only"));
        Ok(())
    }

    const MANIFEST: &str = r#"{
        "id": "org.example.everything", "version": "1.4.0", "name": "Example",
        "description": "Catalogs and streams", "types": ["movie", "series"],
        "idPrefixes": ["tt"],
        "resources": [
            "catalog",
            {"name": "meta", "types": ["series"], "idPrefixes": ["tt", "kitsu"]},
            {"name": "stream", "types": ["movie", "series"]},
            42
        ],
        "catalogs": [
            {"type": "movie", "id": "top", "name": "Top", "extra": [{"name": "search"}, {"name": "skip"}]},
            {"type": "series", "id": "find", "name": "Find", "extraRequired": ["search"], "extraSupported": ["search"]}
        ],
        "behaviorHints": {"configurable": true, "p2p": true},
        "somethingNew": {"ignored": true}
    }"#;

    #[test]
    fn nulls_anywhere_count_as_missing() -> anyhow::Result<()> {
        let manifest: Manifest = from_json(
            r#"{"id": "x", "name": "X", "version": "1", "description": null, "logo": null,
                "types": ["movie", null], "resources": ["stream", null],
                "catalogs": [{"type": "movie", "id": "top", "name": null, "extra": null}],
                "behaviorHints": {"configurable": null}}"#,
        )?;
        assert_eq!(manifest.validate(), Ok(()));
        assert_eq!(manifest.description, "");
        assert_eq!(manifest.types, vec!["movie"]);
        assert_eq!(manifest.catalogs[0].name, "");
        let answer: StreamAnswer = from_json(
            r#"{"streams": [{"infoHash": "abc", "name": null, "sources": null, "fileIdx": null}]}"#,
        )?;
        assert_eq!(answer.streams.len(), 1);
        Ok(())
    }

    #[test]
    fn reads_manifests_with_mixed_resource_entries() -> anyhow::Result<()> {
        let manifest: Manifest = serde_json::from_str(MANIFEST)?;
        assert_eq!(manifest.validate(), Ok(()));
        assert_eq!(manifest.resource_names(), ["catalog", "meta", "stream"]);
        assert!(manifest.behavior_hints.configurable);
        assert!(manifest.supports("stream", "movie", "tt0063350"));
        assert!(manifest.supports("meta", "series", "kitsu:1"));
        assert!(
            !manifest.supports("meta", "movie", "tt0063350"),
            "meta is series only"
        );
        assert!(
            !manifest.supports("stream", "movie", "kitsu:1"),
            "manifest prefixes apply"
        );
        assert!(!manifest.supports("subtitles", "movie", "tt1"));

        let top = &manifest.catalogs[0];
        assert!(top.supports_extra("search") && top.browsable());
        let find = &manifest.catalogs[1];
        assert!(find.requires_extra("search") && !find.browsable());
        Ok(())
    }

    #[test]
    fn rejects_incomplete_manifests() -> anyhow::Result<()> {
        let manifest: Manifest =
            serde_json::from_str(r#"{"id": "x", "name": "X", "version": "1"}"#)?;
        assert!(manifest.validate().is_err());
        let nameless: Manifest =
            serde_json::from_str(r#"{"id": "x", "version": "1", "resources": ["stream"]}"#)?;
        assert!(nameless.validate().is_err());
        Ok(())
    }

    #[test]
    fn normalises_pasted_urls() {
        assert_eq!(
            manifest_url("stremio://addon.example.org/abc/manifest.json").as_deref(),
            Ok("https://addon.example.org/abc/manifest.json")
        );
        assert_eq!(
            manifest_url(" https://addon.example.org/ ").as_deref(),
            Ok("https://addon.example.org/manifest.json")
        );
        assert!(manifest_url("ftp://x/manifest.json").is_err());
        assert!(manifest_url("addon.example.org").is_err());
        assert_eq!(
            base_url("https://addon.example.org/conf=%7B%7D/manifest.json"),
            "https://addon.example.org/conf=%7B%7D"
        );
    }

    #[test]
    fn shares_only_plain_manifest_urls() {
        let share = |url: &str| shareable_url(url, false);
        assert_eq!(
            share("https://torrentio.strem.fun/manifest.json").as_deref(),
            Some("https://torrentio.strem.fun/manifest.json")
        );
        // Configured add-ons keep settings, often a debrid key, in the path.
        assert_eq!(
            share("https://torrentio.strem.fun/realdebrid=KEY/manifest.json"),
            None
        );
        assert_eq!(share("https://a.example/manifest.json?token=x"), None);
        assert_eq!(share("https://me:pw@a.example/manifest.json"), None);
        assert_eq!(share("http://a.example/manifest.json"), None);
        assert_eq!(shareable_url("https://a.example/manifest.json", true), None);
    }

    #[test]
    fn builds_resource_paths() {
        assert_eq!(
            resource_path("stream", "series", "tt0944947:1:2", &[]),
            "/stream/series/tt0944947%3A1%3A2.json"
        );
        assert_eq!(
            resource_path(
                "catalog",
                "movie",
                "top",
                &[("search", "night of the living dead"), ("skip", "100")]
            ),
            "/catalog/movie/top/search=night%20of%20the%20living%20dead&skip=100.json"
        );
        assert_eq!(encode_component("a&b=c/d"), "a%26b%3Dc%2Fd");
    }

    #[test]
    fn reads_streams_and_their_trackers() -> anyhow::Result<()> {
        let answer: StreamAnswer = serde_json::from_str(
            r#"{"streams": [
                {"name": "Example\n1080p", "title": "Some.Release.1080p", "infoHash": "abcdef0123456789abcdef0123456789abcdef01",
                 "fileIdx": 3, "sources": ["tracker:udp://tracker.example.org:1337/announce", "dht:abcdef", "tracker:javascript:x"],
                 "behaviorHints": {"bingeGroup": "example-1080p", "filename": "Some.Release.mkv", "videoSize": 1234}},
                {"url": "https://cdn.example.org/v.mp4?token=secret", "name": "Direct"},
                {"externalUrl": "https://example.org/watch"}
            ]}"#,
        )?;
        let torrent = &answer.streams[0];
        assert_eq!(torrent.description.as_deref(), Some("Some.Release.1080p"));
        assert_eq!(torrent.file_idx, Some(3));
        assert_eq!(
            torrent.trackers(),
            ["udp://tracker.example.org:1337/announce"]
        );
        assert_eq!(torrent.behavior_hints.video_size, Some(1234));
        assert!(!format!("{:?}", answer.streams[1]).contains("secret"));
        Ok(())
    }

    #[test]
    fn reads_meta_with_episodes() -> anyhow::Result<()> {
        let answer: MetaAnswer = serde_json::from_str(
            r#"{"meta": {"id": "tt0944947", "type": "series", "name": "A Show",
                "videos": [{"id": "tt0944947:1:1", "name": "Pilot", "season": 1, "number": 1},
                           {"id": "tt0944947:1:2", "title": "Second", "season": 1, "episode": 2, "released": "2011-04-24T00:00:00.000Z"}]}}"#,
        )?;
        let meta = answer.meta.unwrap_or_default();
        assert_eq!(meta.videos.len(), 2);
        assert_eq!(
            (meta.videos[0].title.as_str(), meta.videos[0].episode),
            ("Pilot", Some(1))
        );
        assert_eq!(meta.videos[1].episode, Some(2));
        Ok(())
    }
}
