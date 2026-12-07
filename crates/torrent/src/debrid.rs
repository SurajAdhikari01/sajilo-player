//! Debrid services as a stream source: Real-Debrid, `AllDebrid`, Premiumize
//! and `TorBox`.
//!
//! A debrid service keeps torrents on its own servers and hands back a direct
//! HTTPS link. Sajilo asks it for the release being started at the same time as
//! P2P: when the service already has it, its link plays at once with instant
//! seeking; when it doesn't, Sajilo takes back what it added and P2P carries on.
//! Nothing here downloads on the service's side for later.

use std::time::Duration;

use anyhow::{Context as _, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// How long a service may take to show a release as ready before Sajilo
/// counts it as not cached. Cached releases are ready within a second or two.
const READY_WITHIN: Duration = Duration::from_secs(8);

/// A debrid service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Service {
    /// real-debrid.com
    RealDebrid,
    /// alldebrid.com
    AllDebrid,
    /// premiumize.me
    Premiumize,
    /// torbox.app
    TorBox,
}

impl Service {
    /// Every service, for the Settings picker.
    pub const ALL: [Self; 4] = [
        Self::RealDebrid,
        Self::AllDebrid,
        Self::Premiumize,
        Self::TorBox,
    ];

    /// Its name as people know it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::RealDebrid => "Real-Debrid",
            Self::AllDebrid => "AllDebrid",
            Self::Premiumize => "Premiumize",
            Self::TorBox => "TorBox",
        }
    }

    /// Where the viewer finds their API token.
    #[must_use]
    pub const fn token_page(self) -> &'static str {
        match self {
            Self::RealDebrid => "https://real-debrid.com/apitoken",
            Self::AllDebrid => "https://alldebrid.com/apikeys",
            Self::Premiumize => "https://www.premiumize.me/account",
            Self::TorBox => "https://torbox.app/settings",
        }
    }
}

/// The signed-in account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// User name, when the service says.
    pub name: String,
    /// The account can use the service (premium or a paid plan).
    pub premium: bool,
}

/// A file in a release on the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// The service's id for it (Real-Debrid, `TorBox`), or its link
    /// (`AllDebrid`, Premiumize).
    pub id: String,
    /// Path within the release.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
}

/// A release the service has ready, with a direct link to the chosen file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// Direct HTTPS link mpv can play and seek.
    pub url: String,
    /// The file's name.
    pub file_name: String,
    /// What Sajilo added to the account, to take away later; `None` when
    /// nothing was stored (Premiumize).
    pub added: Option<String>,
}

/// Which of a release's files is the video wanted, by the same rule as for
/// torrents.
///
/// That is the one the source named (`file_idx`, an index into `files`), else
/// the one numbered as `video_key`, else for a film the largest.
#[must_use]
pub fn choose_file(files: &[File], file_idx: Option<usize>, video_key: &str) -> Option<usize> {
    let videos = crate::episode::order_episodes(
        files
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f.path.clone(), f.size)),
    );
    crate::planner::pick_video(&videos, file_idx, video_key).map(|v| v.file_id)
}

/// The magnet and info hash to ask a service for: a torrent's own magnet, or
/// one made from its hash. `None` for a `.torrent` link with no known hash.
#[must_use]
pub fn magnet_of(link: &str, infohash: Option<&str>) -> Option<(String, String)> {
    let from_link = link
        .strip_prefix("magnet:?")
        .and_then(|query| {
            query.split('&').find_map(|part| {
                part.strip_prefix("xt=urn:btih:")
                    .or_else(|| part.strip_prefix("xt=urn%3Abtih%3A"))
            })
        })
        .map(str::to_owned);
    let hash = infohash.map(str::to_owned).or(from_link)?.to_lowercase();
    if hash.is_empty() {
        return None;
    }
    let magnet = if link.starts_with("magnet:") {
        link.to_owned()
    } else {
        format!("magnet:?xt=urn:btih:{hash}")
    };
    Some((magnet, hash))
}

pub(crate) fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(15))
        .build()?)
}

/// Checks the token and returns the account.
///
/// # Errors
/// Fails on network errors and on a token the service turns down.
pub async fn account(service: Service, token: &str) -> anyhow::Result<Account> {
    let client = client()?;
    let body = match service {
        Service::RealDebrid => {
            get(&client, "https://api.real-debrid.com/rest/1.0/user", token).await?
        }
        Service::AllDebrid => {
            get(
                &client,
                "https://api.alldebrid.com/v4/user?agent=sajilo",
                token,
            )
            .await?
        }
        Service::Premiumize => {
            get(&client, "https://www.premiumize.me/api/account/info", token).await?
        }
        Service::TorBox => get(&client, "https://api.torbox.app/v1/api/user/me", token).await?,
    };
    parse_account(service, &body)
}

/// Asks the service for one video of a release: `Ok(None)` when it doesn't
/// have the release ready, in which case nothing is left in the account.
///
/// # Errors
/// Fails on network errors and on answers the service marks as errors.
pub async fn resolve(
    service: Service,
    token: &str,
    magnet: &str,
    infohash: &str,
    file_idx: Option<usize>,
    video_key: &str,
) -> anyhow::Result<Option<Ready>> {
    let client = client()?;
    match service {
        Service::RealDebrid => real_debrid(&client, token, magnet, file_idx, video_key).await,
        Service::AllDebrid => all_debrid(&client, token, magnet, file_idx, video_key).await,
        Service::Premiumize => premiumize(&client, token, magnet, file_idx, video_key).await,
        Service::TorBox => torbox(&client, token, magnet, infohash, file_idx, video_key).await,
    }
}

/// Takes a release Sajilo added back out of the account.
///
/// # Errors
/// Fails on network errors.
pub async fn remove(service: Service, token: &str, id: &str) -> anyhow::Result<()> {
    if service == Service::TorBox
        && let Some(id) = id.strip_prefix(crate::usenet::ADDED_PREFIX)
    {
        return crate::usenet::remove(token, id).await;
    }
    let client = client()?;
    let request = match service {
        Service::RealDebrid => client.delete(format!(
            "https://api.real-debrid.com/rest/1.0/torrents/delete/{id}"
        )),
        Service::AllDebrid => client
            .post("https://api.alldebrid.com/v4/magnet/delete?agent=sajilo")
            .form(&[("id", id)]),
        Service::Premiumize => return Ok(()),
        Service::TorBox => client
            .post("https://api.torbox.app/v1/api/torrents/controltorrent")
            .json(&serde_json::json!({
                "operation": "delete",
                "torrent_id": id.parse::<u64>().unwrap_or_default(),
            })),
    };
    request
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

pub(crate) async fn get(client: &reqwest::Client, url: &str, token: &str) -> anyhow::Result<Value> {
    let response = client.get(url).bearer_auth(token).send().await?;
    read(response).await
}

async fn post_form(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    form: &[(&str, &str)],
) -> anyhow::Result<Value> {
    let response = client
        .post(url)
        .bearer_auth(token)
        .form(form)
        .send()
        .await?;
    read(response).await
}

/// The JSON body, or an error naming the status and the service's message.
pub(crate) async fn read(response: reqwest::Response) -> anyhow::Result<Value> {
    let status = response.status();
    let text = response.text().await?;
    let body: Value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).with_context(|| format!("unreadable answer ({status})"))?
    };
    if status.is_success() {
        service_error(&body).map_or(Ok(body), |message| bail!("{message}"))
    } else {
        bail!(
            "{status}: {}",
            service_error(&body).unwrap_or_else(|| "request refused".to_owned())
        )
    }
}

/// The error a service put in an answer, in any of their envelopes.
fn service_error(body: &Value) -> Option<String> {
    if body.get("status").and_then(Value::as_str) == Some("error") {
        let message = body
            .pointer("/error/message")
            .or_else(|| body.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("error");
        return Some(message.to_owned());
    }
    if body.get("success").and_then(Value::as_bool) == Some(false) {
        return Some(
            body.get("detail")
                .or_else(|| body.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("error")
                .to_owned(),
        );
    }
    body.get("error")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn number(value: &Value, key: &str) -> u64 {
    match value.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or_default(),
        Some(Value::String(s)) => s.parse().unwrap_or_default(),
        _ => 0,
    }
}

/// The account in a service's answer to its user call.
///
/// # Errors
/// Fails when the answer doesn't describe an account.
pub fn parse_account(service: Service, body: &Value) -> anyhow::Result<Account> {
    let (user, premium) = match service {
        Service::RealDebrid => (body, text(body, "type") == "premium"),
        Service::AllDebrid => {
            let user = body
                .pointer("/data/user")
                .context("no user in the answer")?;
            (
                user,
                user.get("isPremium").and_then(Value::as_bool) == Some(true),
            )
        }
        Service::Premiumize => {
            let until = number(body, "premium_until");
            (body, until > crate::library::now_secs())
        }
        Service::TorBox => {
            let user = body.get("data").context("no user in the answer")?;
            (user, number(user, "plan") > 0)
        }
    };
    let name = ["username", "email", "customer_id"]
        .iter()
        .map(|k| text(user, k))
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    Ok(Account { name, premium })
}

// Real-Debrid: add, pick the file, and see whether it is downloaded at once.

/// A Real-Debrid torrent's state and files.
#[derive(Debug, Default, Deserialize)]
struct RdInfo {
    #[serde(default)]
    status: String,
    #[serde(default)]
    files: Vec<RdFile>,
    #[serde(default)]
    links: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RdFile {
    id: u64,
    #[serde(default)]
    path: String,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    selected: u8,
}

/// The link for the chosen file: Real-Debrid lists one link per selected
/// file, in file order.
fn rd_link(info: &RdInfo, chosen: u64) -> Option<&String> {
    let mut selected: Vec<u64> = info
        .files
        .iter()
        .filter(|f| f.selected == 1)
        .map(|f| f.id)
        .collect();
    selected.sort_unstable();
    let index = selected.iter().position(|&id| id == chosen)?;
    info.links.get(index)
}

async fn real_debrid(
    client: &reqwest::Client,
    token: &str,
    magnet: &str,
    file_idx: Option<usize>,
    video_key: &str,
) -> anyhow::Result<Option<Ready>> {
    const API: &str = "https://api.real-debrid.com/rest/1.0";
    let added = post_form(
        client,
        &format!("{API}/torrents/addMagnet"),
        token,
        &[("magnet", magnet)],
    )
    .await?;
    let id = text(&added, "id");
    if id.is_empty() {
        bail!("Real-Debrid didn't add the magnet");
    }
    let outcome = async {
        let started = std::time::Instant::now();
        let mut chosen: Option<RdFile> = None;
        while started.elapsed() < READY_WITHIN {
            let info: RdInfo = serde_json::from_value(
                get(client, &format!("{API}/torrents/info/{id}"), token).await?,
            )?;
            match info.status.as_str() {
                "waiting_files_selection" if chosen.is_none() => {
                    let files: Vec<File> = info
                        .files
                        .iter()
                        .map(|f| File {
                            id: f.id.to_string(),
                            path: f.path.trim_start_matches('/').to_owned(),
                            size: f.bytes,
                        })
                        .collect();
                    let Some(index) = choose_file(&files, file_idx, video_key) else {
                        return Ok(None);
                    };
                    let file = info.files.into_iter().nth(index).context("file gone")?;
                    post_form(
                        client,
                        &format!("{API}/torrents/selectFiles/{id}"),
                        token,
                        &[("files", &file.id.to_string())],
                    )
                    .await?;
                    chosen = Some(file);
                }
                "downloaded" => {
                    let Some(file) = chosen else {
                        return Ok(None);
                    };
                    let link = rd_link(&info, file.id).context("no link for the file")?;
                    let unrestricted = post_form(
                        client,
                        &format!("{API}/unrestrict/link"),
                        token,
                        &[("link", link)],
                    )
                    .await?;
                    let url = text(&unrestricted, "download");
                    if url.is_empty() {
                        return Ok(None);
                    }
                    let file_name = file.path.rsplit('/').next().unwrap_or_default().to_owned();
                    return Ok(Some(Ready {
                        url,
                        file_name,
                        added: Some(id.clone()),
                    }));
                }
                "magnet_conversion" | "waiting_files_selection" => {}
                // Downloading, queued or failed: not something to play now.
                _ => return Ok(None),
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        anyhow::Ok(None)
    }
    .await;
    if !matches!(outcome, Ok(Some(_))) {
        remove(Service::RealDebrid, token, &id).await.ok();
    }
    outcome
}

// AllDebrid: upload says at once whether the magnet is ready.

/// Every file in `AllDebrid`'s nested file tree, with its path and link.
fn ad_files(nodes: &[Value], prefix: &str, out: &mut Vec<File>) {
    for node in nodes {
        let name = text(node, "n");
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if let Some(children) = node.get("e").and_then(Value::as_array) {
            ad_files(children, &path, out);
        } else {
            out.push(File {
                id: text(node, "l"),
                size: number(node, "s"),
                path,
            });
        }
    }
}

async fn all_debrid(
    client: &reqwest::Client,
    token: &str,
    magnet: &str,
    file_idx: Option<usize>,
    video_key: &str,
) -> anyhow::Result<Option<Ready>> {
    const API: &str = "https://api.alldebrid.com";
    let uploaded = post_form(
        client,
        &format!("{API}/v4/magnet/upload?agent=sajilo"),
        token,
        &[("magnets[]", magnet)],
    )
    .await?;
    let item = uploaded
        .pointer("/data/magnets/0")
        .context("no magnet in the answer")?;
    let id = text(item, "id");
    if id.is_empty() {
        bail!("AllDebrid didn't add the magnet");
    }
    let outcome = async {
        if item.get("ready").and_then(Value::as_bool) != Some(true) {
            return Ok(None);
        }
        let listed = post_form(
            client,
            &format!("{API}/v4/magnet/files?agent=sajilo"),
            token,
            &[("id[]", &id)],
        )
        .await?;
        let mut files = Vec::new();
        if let Some(tree) = listed
            .pointer("/data/magnets/0/files")
            .and_then(Value::as_array)
        {
            ad_files(tree, "", &mut files);
        }
        let Some(index) = choose_file(&files, file_idx, video_key) else {
            return Ok(None);
        };
        let file = &files[index];
        let unlocked = post_form(
            client,
            &format!("{API}/v4/link/unlock?agent=sajilo"),
            token,
            &[("link", &file.id)],
        )
        .await?;
        let mut url = unlocked
            .pointer("/data/link")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let delayed = unlocked.pointer("/data/delayed").map(Value::to_string);
        if url.is_empty()
            && let Some(delayed) = delayed
        {
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let state = post_form(
                    client,
                    &format!("{API}/v4/link/delayed?agent=sajilo"),
                    token,
                    &[("id", &delayed)],
                )
                .await?;
                if let Some(link) = state.pointer("/data/link").and_then(Value::as_str) {
                    link.clone_into(&mut url);
                    break;
                }
            }
        }
        if url.is_empty() {
            return Ok(None);
        }
        Ok(Some(Ready {
            url,
            file_name: file.path.rsplit('/').next().unwrap_or_default().to_owned(),
            added: Some(id.clone()),
        }))
    }
    .await;
    if !matches!(outcome, Ok(Some(_))) {
        remove(Service::AllDebrid, token, &id).await.ok();
    }
    outcome
}

// Premiumize: a direct download link straight from the magnet, stored nowhere.

/// The files in Premiumize's `directdl` answer.
fn pm_files(body: &Value) -> Vec<File> {
    body.get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| File {
                    id: text(item, "link"),
                    path: text(item, "path"),
                    size: number(item, "size"),
                })
                .filter(|f| !f.id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

async fn premiumize(
    client: &reqwest::Client,
    token: &str,
    magnet: &str,
    file_idx: Option<usize>,
    video_key: &str,
) -> anyhow::Result<Option<Ready>> {
    let answer = client
        .post("https://www.premiumize.me/api/transfer/directdl")
        .bearer_auth(token)
        .form(&[("src", magnet)])
        .send()
        .await?;
    // Not cached comes back as an error answer: not a failure, just no.
    let Ok(body) = read(answer).await else {
        return Ok(None);
    };
    let files = pm_files(&body);
    let Some(index) = choose_file(&files, file_idx, video_key) else {
        return Ok(None);
    };
    let file = &files[index];
    Ok(Some(Ready {
        url: file.id.clone(),
        file_name: file.path.rsplit('/').next().unwrap_or_default().to_owned(),
        added: None,
    }))
}

// TorBox: ask whether it is cached, then add it only if it is.

/// Whether `TorBox`'s `checkcached` answer lists the release.
pub(crate) fn tb_cached(body: &Value) -> bool {
    match body.get("data") {
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(items)) => !items.is_empty(),
        _ => false,
    }
}

/// The files of a `TorBox` torrent, from its `mylist` entry.
pub(crate) fn tb_files(body: &Value) -> Vec<File> {
    body.pointer("/data/files")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| File {
                    id: text(item, "id"),
                    path: text(item, "name"),
                    size: number(item, "size"),
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn torbox(
    client: &reqwest::Client,
    token: &str,
    magnet: &str,
    infohash: &str,
    file_idx: Option<usize>,
    video_key: &str,
) -> anyhow::Result<Option<Ready>> {
    const API: &str = "https://api.torbox.app/v1/api";
    if infohash.is_empty() {
        return Ok(None);
    }
    let cached = get(
        client,
        &format!("{API}/torrents/checkcached?hash={infohash}&format=list"),
        token,
    )
    .await?;
    if !tb_cached(&cached) {
        return Ok(None);
    }
    let added = post_form(
        client,
        &format!("{API}/torrents/createtorrent"),
        token,
        &[("magnet", magnet), ("add_only_if_cached", "true")],
    )
    .await?;
    let id = added
        .pointer("/data/torrent_id")
        .map(Value::to_string)
        .unwrap_or_default();
    if id.is_empty() {
        return Ok(None);
    }
    let outcome = async {
        let listed = get(
            client,
            &format!("{API}/torrents/mylist?id={id}&bypass_cache=true"),
            token,
        )
        .await?;
        let files = tb_files(&listed);
        let Some(index) = choose_file(&files, file_idx, video_key) else {
            return Ok(None);
        };
        let file = &files[index];
        let link = client
            .get(format!("{API}/torrents/requestdl"))
            .query(&[
                ("token", token),
                ("torrent_id", id.as_str()),
                ("file_id", file.id.as_str()),
            ])
            .send()
            .await?;
        let body = read(link).await?;
        let url = body
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if url.is_empty() {
            return Ok(None);
        }
        Ok(Some(Ready {
            url,
            file_name: file.path.rsplit('/').next().unwrap_or_default().to_owned(),
            added: Some(id.clone()),
        }))
    }
    .await;
    if !matches!(outcome, Ok(Some(_))) {
        remove(Service::TorBox, token, &id).await.ok();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(path: &str, size: u64) -> File {
        File {
            id: path.to_owned(),
            path: path.to_owned(),
            size,
        }
    }

    #[test]
    fn chooses_the_episode_asked_for() {
        let files = vec![
            file("Show.S01/Show.S01E01.mkv", 900),
            file("Show.S01/Show.S01E02.mkv", 900),
            file("Show.S01/Sample/sample.mkv", 10),
            file("Show.S01/info.nfo", 1),
        ];
        assert_eq!(choose_file(&files, None, "1:2"), Some(1));
        assert_eq!(choose_file(&files, Some(0), "1:2"), Some(0));
        assert_eq!(choose_file(&files, None, "1:5"), None);
        let film = vec![file("Film/film.mkv", 4000), file("Film/extra.mkv", 200)];
        assert_eq!(choose_file(&film, None, "movie"), Some(0));
    }

    #[test]
    fn makes_magnets_from_links_and_hashes() {
        let magnet = "magnet:?xt=urn:btih:ABCDEF&dn=Show&tr=udp://t";
        assert_eq!(
            magnet_of(magnet, None),
            Some((magnet.to_owned(), "abcdef".to_owned()))
        );
        assert_eq!(
            magnet_of("https://indexer/get/1.torrent", Some("ABC")),
            Some(("magnet:?xt=urn:btih:abc".to_owned(), "abc".to_owned()))
        );
        assert_eq!(magnet_of("https://indexer/get/1.torrent", None), None);
    }

    #[test]
    fn reads_accounts() {
        let rd = json!({"username": "ana", "type": "premium", "premium": 86400});
        assert_eq!(
            parse_account(Service::RealDebrid, &rd).ok(),
            Some(Account {
                name: "ana".to_owned(),
                premium: true
            })
        );
        let ad =
            json!({"status": "success", "data": {"user": {"username": "bo", "isPremium": false}}});
        assert_eq!(
            parse_account(Service::AllDebrid, &ad)
                .map(|a| a.premium)
                .ok(),
            Some(false)
        );
        let pm =
            json!({"status": "success", "customer_id": "42", "premium_until": 4_102_444_800_u64});
        assert_eq!(
            parse_account(Service::Premiumize, &pm).ok(),
            Some(Account {
                name: "42".to_owned(),
                premium: true
            })
        );
        let tb = json!({"success": true, "data": {"email": "c@d", "plan": 2}});
        assert_eq!(
            parse_account(Service::TorBox, &tb).map(|a| a.premium).ok(),
            Some(true)
        );
    }

    #[test]
    fn finds_errors_in_every_envelope() {
        assert_eq!(
            service_error(
                &json!({"status": "error", "error": {"code": "AUTH_BAD_APIKEY", "message": "bad key"}})
            ),
            Some("bad key".to_owned())
        );
        assert_eq!(
            service_error(&json!({"status": "error", "message": "not cached"})),
            Some("not cached".to_owned())
        );
        assert_eq!(
            service_error(
                &json!({"success": false, "error": "BAD_TOKEN", "detail": "Invalid token"})
            ),
            Some("Invalid token".to_owned())
        );
        assert_eq!(
            service_error(&json!({"error": "bad_token", "error_code": 8})),
            Some("bad_token".to_owned())
        );
        assert_eq!(
            service_error(&json!({"success": true, "error": null})),
            None
        );
        assert_eq!(service_error(&json!({"status": "success"})), None);
    }

    #[test]
    fn real_debrid_link_follows_the_selected_files() {
        let info = RdInfo {
            status: "downloaded".to_owned(),
            files: vec![
                RdFile {
                    id: 1,
                    selected: 0,
                    ..RdFile::default()
                },
                RdFile {
                    id: 3,
                    selected: 1,
                    ..RdFile::default()
                },
                RdFile {
                    id: 2,
                    selected: 1,
                    ..RdFile::default()
                },
            ],
            links: vec!["a".to_owned(), "b".to_owned()],
        };
        assert_eq!(rd_link(&info, 2).map(String::as_str), Some("a"));
        assert_eq!(rd_link(&info, 3).map(String::as_str), Some("b"));
        assert_eq!(rd_link(&info, 1), None);
    }

    #[test]
    fn flattens_alldebrid_file_trees() {
        let tree = json!([
            {"n": "Show", "e": [
                {"n": "S01E01.mkv", "s": 900, "l": "https://alldebrid.com/f/1"},
                {"n": "Subs", "e": [{"n": "en.srt", "s": "2", "l": "https://alldebrid.com/f/2"}]}
            ]}
        ]);
        let mut files = Vec::new();
        ad_files(
            tree.as_array().map(Vec::as_slice).unwrap_or_default(),
            "",
            &mut files,
        );
        assert_eq!(
            files,
            vec![
                File {
                    id: "https://alldebrid.com/f/1".to_owned(),
                    path: "Show/S01E01.mkv".to_owned(),
                    size: 900
                },
                File {
                    id: "https://alldebrid.com/f/2".to_owned(),
                    path: "Show/Subs/en.srt".to_owned(),
                    size: 2
                },
            ]
        );
    }

    #[test]
    fn reads_premiumize_and_torbox_answers() {
        let pm = json!({"status": "success", "content": [
            {"path": "Film/film.mkv", "size": "4000", "link": "https://pm/1"},
            {"path": "Film/broken", "size": 1}
        ]});
        assert_eq!(
            pm_files(&pm),
            vec![File {
                id: "https://pm/1".to_owned(),
                path: "Film/film.mkv".to_owned(),
                size: 4000
            }]
        );
        assert!(tb_cached(
            &json!({"success": true, "data": [{"hash": "ab"}]})
        ));
        assert!(tb_cached(
            &json!({"success": true, "data": {"ab": {"name": "x"}}})
        ));
        assert!(!tb_cached(&json!({"success": true, "data": []})));
        assert!(!tb_cached(&json!({"success": true, "data": null})));
        let tb = json!({"data": {"files": [{"id": 0, "name": "Show/S01E01.mkv", "size": 900}]}});
        assert_eq!(
            tb_files(&tb),
            vec![File {
                id: "0".to_owned(),
                path: "Show/S01E01.mkv".to_owned(),
                size: 900
            }]
        );
    }
}
