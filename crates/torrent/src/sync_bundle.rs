//! Backup, restore (`A8`), client-side encrypted cloud sync, and LAN device
//! sync (`G2`).

use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::routing::get;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::pbkdf2;
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::addon::store::AddonStore;
use crate::library::{Library, Location, Title, now_secs};

const BUNDLE_VERSION: u32 = 1;
const PBKDF2_ITERS: u32 = 100_000;

/// Portable `.sajilo-backup` JSON bundle containing library, addons, and settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupBundle {
    /// Bundle format version.
    pub version: u32,
    /// Unix timestamp (seconds) when exported.
    pub exported_at: u64,
    /// Library state (titles, progress, settings, history).
    pub library: Library,
    /// Installed Stremio add-ons.
    pub addons: AddonStore,
}

impl Default for BackupBundle {
    fn default() -> Self {
        Self {
            version: BUNDLE_VERSION,
            exported_at: 0,
            library: Library::default(),
            addons: AddonStore::default(),
        }
    }
}

/// Summary of merging a [`BackupBundle`] into the local library and add-ons.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// Number of new titles added.
    pub titles_added: usize,
    /// Number of episode/movie progress entries updated.
    pub progress_updated: usize,
    /// Number of new add-ons installed.
    pub addons_added: usize,
}

/// Exports the local library and add-ons into a [`BackupBundle`].
///
/// By default (`include_secrets == false`), all API keys, OAuth tokens,
/// passwords, and server credentials are stripped.
#[must_use]
pub fn export_bundle(
    library: &Library,
    addons: &AddonStore,
    include_secrets: bool,
) -> BackupBundle {
    let mut lib = library.clone();
    // Files on media servers and shares are listed again at the next sync, and
    // their addresses hold the server's token or password.
    lib.files
        .retain(|f| matches!(f.location(), Location::Path(_)));
    if !include_secrets {
        let s = &mut lib.settings;
        s.tmdb_api_key.clear();
        s.opensubtitles_api_key.clear();
        s.subdl_api_key.clear();
        s.mdblist_api_key.clear();
        s.debrid_token.clear();
        s.debrid_accounts.clear();
        s.trakt = None;
        s.simkl = None;
        s.anilist = None;
        s.mal = None;
        s.translator.api_key.clear();
        s.torznab_server.api_key.clear();
        s.socks5_proxy.clear();
        for srv in &mut s.servers {
            srv.token.clear();
        }
        for share in &mut s.webdav_shares {
            share.username.clear();
            share.password.clear();
        }
        for idx in &mut s.indexers {
            idx.api_key.clear();
        }
    }
    BackupBundle {
        version: BUNDLE_VERSION,
        exported_at: now_secs(),
        library: lib,
        addons: addons.clone(),
    }
}

/// Merges `bundle` into `library` and `addons` without losing local progress.
pub fn merge_bundle(
    library: &mut Library,
    addons: &mut AddonStore,
    bundle: BackupBundle,
) -> MergeReport {
    let mut report = MergeReport::default();

    for addon in bundle.addons.addons {
        let exists = addons
            .addons
            .iter()
            .any(|a| a.manifest.id == addon.manifest.id || a.manifest_url == addon.manifest_url);
        if !exists {
            addons.upsert(addon);
            report.addons_added += 1;
        }
    }

    for incoming in bundle.library.titles {
        if let Some(existing) = library.title_mut(&incoming.id) {
            existing.watchlist |= incoming.watchlist;
            existing.favorite |= incoming.favorite;
            existing.follow |= incoming.follow;
            for (key, prog) in incoming.progress {
                let before = existing.progress.get(&key).cloned();
                existing
                    .progress
                    .entry(key)
                    .and_modify(|p| p.merge(prog.clone()))
                    .or_insert_with(|| prog.clone());
                if before.is_none_or(|b| b != prog) {
                    report.progress_updated += 1;
                }
            }
        } else {
            report.progress_updated += incoming.progress.len();
            library.titles.push(incoming);
            report.titles_added += 1;
        }
    }

    report
}

/// Client-side encrypted backup envelope (`PBKDF2-HMAC-SHA256` + `ChaCha20-Poly1305`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    /// Envelope version.
    pub v: u32,
    /// Hex-encoded 16-byte PBKDF2 salt.
    pub salt: String,
    /// Hex-encoded 12-byte AEAD nonce.
    pub nonce: String,
    /// Hex-encoded ciphertext + Poly1305 tag.
    pub ciphertext: String,
}

/// Encrypts `bundle` with `passphrase` using `PBKDF2-HMAC-SHA256` + `ChaCha20-Poly1305`.
///
/// # Errors
/// Fails when `passphrase` is empty or the system RNG / AEAD fails.
pub fn encrypt_bundle(bundle: &BackupBundle, passphrase: &str) -> anyhow::Result<String> {
    anyhow::ensure!(!passphrase.is_empty(), "passphrase cannot be empty");
    let plaintext = serde_json::to_vec(bundle).context("serializing backup bundle")?;
    let rng = SystemRandom::new();
    let mut salt = [0_u8; 16];
    let mut nonce_bytes = [0_u8; 12];
    rng.fill(&mut salt)
        .map_err(|_| anyhow::anyhow!("RNG failed"))?;
    rng.fill(&mut nonce_bytes)
        .map_err(|_| anyhow::anyhow!("RNG failed"))?;

    let key = derive_key(passphrase, &salt)?;
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let mut in_out = plaintext;
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut in_out)
        .map_err(|_| anyhow::anyhow!("encryption failed"))?;

    let env = EncryptedEnvelope {
        v: 1,
        salt: to_hex(&salt),
        nonce: to_hex(&nonce_bytes),
        ciphertext: to_hex(&in_out),
    };
    serde_json::to_string_pretty(&env).context("serializing encrypted envelope")
}

/// Decrypts an [`EncryptedEnvelope`] JSON string with `passphrase`.
///
/// # Errors
/// Fails when the passphrase is wrong or the envelope is corrupted.
pub fn decrypt_bundle(encrypted_json: &str, passphrase: &str) -> anyhow::Result<BackupBundle> {
    anyhow::ensure!(!passphrase.is_empty(), "passphrase cannot be empty");
    let env: EncryptedEnvelope =
        serde_json::from_str(encrypted_json).context("parsing encrypted backup envelope")?;
    let salt = from_hex(&env.salt).context("invalid salt")?;
    let nonce_vec = from_hex(&env.nonce).context("invalid nonce")?;
    anyhow::ensure!(nonce_vec.len() == 12, "invalid nonce length");
    let mut nonce_arr = [0_u8; 12];
    nonce_arr.copy_from_slice(&nonce_vec);

    let mut ciphertext = from_hex(&env.ciphertext).context("invalid ciphertext")?;
    let key = derive_key(passphrase, &salt)?;
    let nonce = Nonce::assume_unique_for_key(nonce_arr);
    let plaintext = key
        .open_in_place(nonce, Aad::empty(), &mut ciphertext)
        .map_err(|_| anyhow::anyhow!("wrong passphrase or corrupted backup"))?;
    serde_json::from_slice(plaintext).context("parsing decrypted backup bundle")
}

fn derive_key(passphrase: &str, salt: &[u8]) -> anyhow::Result<LessSafeKey> {
    let mut raw = [0_u8; 32];
    let iters = NonZeroU32::new(PBKDF2_ITERS).context("invalid iteration count")?;
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        salt,
        passphrase.as_bytes(),
        &mut raw,
    );
    let unbound = UnboundKey::new(&CHACHA20_POLY1305, &raw)
        .map_err(|_| anyhow::anyhow!("invalid key length"))?;
    Ok(LessSafeKey::new(unbound))
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn from_hex(hex: &str) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(hex.len().is_multiple_of(2), "odd hex length");
    let mut out = Vec::with_capacity(hex.len() / 2);
    for chunk in hex.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(chunk).context("non-utf8 hex")?;
        let byte = u8::from_str_radix(s, 16).context("invalid hex digit")?;
        out.push(byte);
    }
    Ok(out)
}

/// Uploads an encrypted backup to a private GitHub Gist (`sajilo-sync.json`).
/// Returns the Gist id.
///
/// # Errors
/// Fails when GitHub rejects the token or the network request fails.
pub async fn push_gist(
    token: &str,
    gist_id: Option<&str>,
    content: &str,
) -> anyhow::Result<String> {
    #[derive(Deserialize)]
    struct GistResp {
        id: String,
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let body = json!({
        "description": "Sajilo encrypted sync backup",
        "public": false,
        "files": {
            "sajilo-sync.json": { "content": content }
        }
    });
    let req = gist_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map_or_else(
            || client.post("https://api.github.com/gists"),
            |id| client.patch(format!("https://api.github.com/gists/{id}")),
        );
    let resp: GistResp = req
        .bearer_auth(token.trim())
        .header("Accept", "application/vnd.github+json")
        .json(&body)
        .send()
        .await
        .context("contacting GitHub Gist")?
        .error_for_status()
        .context("GitHub rejected the Gist token or ID")?
        .json()
        .await
        .context("parsing GitHub Gist response")?;
    Ok(resp.id)
}

/// Downloads the encrypted `sajilo-sync.json` content from a GitHub Gist.
///
/// # Errors
/// Fails when the Gist is missing or GitHub rejects the request.
pub async fn pull_gist(token: &str, gist_id: &str) -> anyhow::Result<String> {
    #[derive(Deserialize)]
    struct GistFile {
        content: Option<String>,
    }
    #[derive(Deserialize)]
    struct GistGet {
        files: std::collections::HashMap<String, GistFile>,
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let resp: GistGet = client
        .get(format!("https://api.github.com/gists/{}", gist_id.trim()))
        .bearer_auth(token.trim())
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("fetching GitHub Gist")?
        .error_for_status()
        .context("GitHub rejected Gist fetch")?
        .json()
        .await
        .context("parsing GitHub Gist")?;
    resp.files
        .get("sajilo-sync.json")
        .and_then(|f| f.content.clone())
        .context("Gist has no sajilo-sync.json file")
}

/// Payload exchanged during LAN device sync (`G2`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanSyncPayload {
    /// Titles, progress, watchlist, and follows to merge.
    pub titles: Vec<Title>,
}

#[derive(Clone)]
struct LanSyncState {
    pin: String,
    payload: Arc<LanSyncPayload>,
}

#[derive(Deserialize)]
struct PinQuery {
    pin: String,
}

async fn lan_sync_handler(
    State(state): State<LanSyncState>,
    Query(q): Query<PinQuery>,
) -> Result<([(header::HeaderName, &'static str); 1], String), StatusCode> {
    if q.pin.trim() == state.pin {
        serde_json::to_string(&*state.payload)
            .map(|body| ([(header::CONTENT_TYPE, "application/json")], body))
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

/// Starts a local HTTP LAN sync server protected by a 6-digit `pin` and
/// announces it via `mDNS` (`_sajilo-sync._tcp.local.`).
///
/// # Errors
/// Fails when the local TCP listener cannot bind.
pub async fn start_lan_sync_server(
    pin: String,
    payload: LanSyncPayload,
) -> anyhow::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0")
        .await
        .context("binding LAN sync port")?;
    let addr = listener.local_addr()?;

    let mdns = mdns_sd::ServiceDaemon::new().ok();
    if let Some(daemon) = &mdns {
        let host = format!("sajilo-{}.local.", addr.port());
        if let Ok(info) = mdns_sd::ServiceInfo::new(
            "_sajilo-sync._tcp.local.",
            "Sajilo",
            &host,
            "",
            addr.port(),
            None,
        ) {
            let _ = daemon.register(info);
        }
    }

    let state = LanSyncState {
        pin,
        payload: Arc::new(payload),
    };
    let app = Router::new()
        .route("/sync", get(lan_sync_handler))
        .with_state(state);

    let handle = tokio::spawn(async move {
        let _keep_mdns = mdns;
        let _ = axum::serve(listener, app).await;
    });
    Ok((addr, handle))
}

/// Pulls and parses a [`LanSyncPayload`] from a peer at `addr` (`host:port`)
/// using its 6-digit `pin`.
///
/// # Errors
/// Fails when the peer is unreachable or rejects the PIN.
pub async fn pull_lan_sync(addr: &str, pin: &str) -> anyhow::Result<LanSyncPayload> {
    let url = format!("http://{}/sync", addr.trim());
    let resp = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?
        .get(&url)
        .query(&[("pin", pin.trim())])
        .send()
        .await
        .context("connecting to LAN peer")?;
    anyhow::ensure!(
        resp.status().is_success(),
        "LAN peer rejected PIN or returned {}",
        resp.status()
    );
    resp.json().await.context("reading LAN sync payload")
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use crate::library::{MOVIE_KEY, Progress, TitleKind};

    #[test]
    fn export_strips_secrets_by_default_and_roundtrips_encryption() {
        let mut lib = Library::default();
        lib.settings.tmdb_api_key = "tmdb_secret".to_owned();
        lib.settings.debrid_token = "rd_secret".to_owned();
        lib.titles.push(Title {
            id: "tmdb:movie:1".to_owned(),
            kind: TitleKind::Movie,
            name: "Matrix".to_owned(),
            watchlist: true,
            ..Title::default()
        });
        let addons = AddonStore::default();

        lib.files.push(crate::library::LocalFile {
            location: Some(Location::Url(
                "http://plex.test/file.mkv?X-Plex-Token=hush".to_owned(),
            )),
            ..serde_json::from_value(json!({
                "root": "", "path": "", "title_id": "t", "key": "movie", "size": 1,
            }))
            .expect("file")
        });

        let stripped = export_bundle(&lib, &addons, false);
        let text = serde_json::to_string(&stripped).expect("json");
        assert!(
            !text.contains("hush"),
            "a server's token travels in no address"
        );
        assert_eq!(stripped.library.settings.tmdb_api_key, "");
        assert_eq!(stripped.library.settings.debrid_token, "");

        let with_secrets = export_bundle(&lib, &addons, true);
        assert_eq!(with_secrets.library.settings.tmdb_api_key, "tmdb_secret");

        let encrypted = encrypt_bundle(&stripped, "correct horse battery staple").expect("encrypt");
        assert!(!encrypted.contains("Matrix"));
        assert!(decrypt_bundle(&encrypted, "wrong passphrase").is_err());

        let decrypted =
            decrypt_bundle(&encrypted, "correct horse battery staple").expect("decrypt");
        assert_eq!(decrypted.library.titles.len(), 1);
        assert_eq!(decrypted.library.titles[0].name, "Matrix");
    }

    #[test]
    fn merge_bundle_preserves_local_and_adds_missing() {
        let mut local = Library::default();
        local.titles.push(Title {
            id: "tmdb:movie:1".to_owned(),
            kind: TitleKind::Movie,
            name: "Matrix".to_owned(),
            progress: std::iter::once((
                MOVIE_KEY.to_owned(),
                Progress {
                    watched: false,
                    position_secs: 100.0,
                    last_watched_at: 50,
                    ..Progress::default()
                },
            ))
            .collect(),
            ..Title::default()
        });

        let mut incoming = Library::default();
        incoming.titles.push(Title {
            id: "tmdb:movie:1".to_owned(),
            kind: TitleKind::Movie,
            name: "Matrix".to_owned(),
            watchlist: true,
            progress: std::iter::once((
                MOVIE_KEY.to_owned(),
                Progress {
                    watched: true,
                    position_secs: 0.0,
                    last_watched_at: 200,
                    ..Progress::default()
                },
            ))
            .collect(),
            ..Title::default()
        });
        incoming.titles.push(Title {
            id: "tmdb:movie:2".to_owned(),
            kind: TitleKind::Movie,
            name: "Inception".to_owned(),
            ..Title::default()
        });

        let bundle = BackupBundle {
            library: incoming,
            ..BackupBundle::default()
        };
        let mut addons = AddonStore::default();
        let report = merge_bundle(&mut local, &mut addons, bundle);
        assert_eq!(report.titles_added, 1);
        assert_eq!(report.progress_updated, 1);
        assert!(local.title("tmdb:movie:1").expect("t1").watchlist);
        assert!(
            local
                .title("tmdb:movie:1")
                .expect("t1")
                .progress
                .get(MOVIE_KEY)
                .expect("p")
                .watched
        );
    }
}
