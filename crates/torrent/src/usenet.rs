//! Usenet releases through `TorBox` (`C4`).
//!
//! A Newznab indexer (added like a Torznab one) answers with NZB links rather
//! than torrents. Nothing here speaks NNTP: `TorBox` fetches the release on its
//! own servers, and when it already has it cached hands back a direct HTTPS
//! link that plays like any debrid stream. Releases it doesn't have are left
//! alone, so nothing downloads on the account for later.

use std::fmt::Write as _;

use anyhow::Context as _;
use serde_json::Value;

use crate::debrid::{self, File, Ready};

const API: &str = "https://api.torbox.app/v1/api/usenet";

/// What [`Ready::added`] holds for a Usenet download, so it is removed
/// through the Usenet endpoint.
pub const ADDED_PREFIX: &str = "usenet:";

/// Whether an indexer link (and its `<enclosure>` type, when given) is an NZB.
#[must_use]
pub fn is_nzb(link: &str, enclosure_type: Option<&str>) -> bool {
    if let Some(kind) = enclosure_type {
        return kind.eq_ignore_ascii_case("application/x-nzb");
    }
    let path = link.split(['?', '#']).next().unwrap_or(link);
    path.to_ascii_lowercase().ends_with(".nzb")
}

/// MD5 of `data` as lowercase hex: `TorBox` names a Usenet release by the MD5
/// of its NZB link. Not used for anything secret.
#[must_use]
#[expect(
    clippy::many_single_char_names,
    reason = "a, b, c, d, f, g and k are the names RFC 1321 uses"
)]
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    // floor(abs(sin(i + 1)) * 2^32), RFC 1321.
    let k: [u32; 64] = std::array::from_fn(|i| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "the RFC 1321 constants are defined this way and fit in 32 bits"
        )]
        let value = ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32;
        value
    });
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for block in message.as_chunks::<64>().0 {
        let words: [u32; 16] = std::array::from_fn(|i| {
            u32::from_le_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ])
        });
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(k[i])
                .wrapping_add(words[g])
                .rotate_left(S[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut hex = String::with_capacity(32);
    for byte in state.iter().flat_map(|w| w.to_le_bytes()) {
        let _infallible = write!(hex, "{byte:02x}");
    }
    hex
}

/// A `multipart/form-data` body of text fields: (content type, bytes).
fn multipart(fields: &[(&str, &str)], boundary: &str) -> (String, Vec<u8>) {
    let mut body = String::new();
    for (name, value) in fields {
        let _infallible = write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        );
    }
    let _infallible = write!(body, "--{boundary}--\r\n");
    (
        format!("multipart/form-data; boundary={boundary}"),
        body.into_bytes(),
    )
}

/// The id of a download `createusenetdownload` made.
fn created_id(body: &Value) -> Option<u64> {
    body.pointer("/data/usenetdownload_id")
        .and_then(Value::as_u64)
}

/// The files of a download from its `mylist` entry (an object, or a list of one).
fn listed_files(body: &Value) -> Vec<File> {
    let entry = match body.get("data") {
        Some(Value::Array(items)) => items.first().cloned(),
        Some(other) => Some(other.clone()),
        None => None,
    };
    entry.map_or_else(Vec::new, |data| {
        debrid::tb_files(&serde_json::json!({ "data": data }))
    })
}

/// Asks `TorBox` for one video of a Usenet release: `Ok(None)` when it doesn't
/// have the release cached, in which case nothing is left in the account.
///
/// # Errors
/// Fails on network errors and on answers `TorBox` marks as errors.
pub async fn resolve(
    token: &str,
    nzb: &str,
    name: &str,
    file_idx: Option<usize>,
    video_key: &str,
) -> anyhow::Result<Option<Ready>> {
    let client = debrid::client()?;
    let hash = md5_hex(nzb.as_bytes());
    let cached = debrid::get(
        &client,
        &format!("{API}/checkcached?hash={hash}&format=list"),
        token,
    )
    .await?;
    if !debrid::tb_cached(&cached) {
        return Ok(None);
    }
    let (content_type, body) = multipart(
        &[
            ("link", nzb),
            ("name", name),
            ("add_only_if_cached", "true"),
        ],
        &format!("sajilo{hash}"),
    );
    let created = client
        .post(crate::endpoint::at(&format!("{API}/createusenetdownload")))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, content_type)
        .body(body)
        .send()
        .await
        .context("contacting TorBox")?;
    let Some(id) = created_id(&debrid::read(created).await?) else {
        return Ok(None);
    };
    let id = id.to_string();
    let outcome = async {
        let listed = debrid::get(
            &client,
            &format!("{API}/mylist?id={id}&bypass_cache=true"),
            token,
        )
        .await?;
        let files = listed_files(&listed);
        let Some(index) = debrid::choose_file(&files, file_idx, video_key) else {
            return Ok(None);
        };
        let file = &files[index];
        let link = client
            .get(crate::endpoint::at(&format!("{API}/requestdl")))
            .query(&[
                ("token", token),
                ("usenet_id", id.as_str()),
                ("file_id", file.id.as_str()),
            ])
            .send()
            .await?;
        let url = debrid::read(link)
            .await?
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if url.is_empty() {
            return Ok(None);
        }
        Ok(Some(Ready {
            service: debrid::Service::TorBox,
            url,
            file_name: file.path.rsplit('/').next().unwrap_or_default().to_owned(),
            added: Some(format!("{ADDED_PREFIX}{id}")),
        }))
    }
    .await;
    if !matches!(outcome, Ok(Some(_))) {
        remove(token, &id).await.ok();
    }
    outcome
}

/// Takes a Usenet download Sajilo added back out of the account.
///
/// # Errors
/// Fails on network errors.
pub async fn remove(token: &str, id: &str) -> anyhow::Result<()> {
    debrid::client()?
        .post(crate::endpoint::at(&format!("{API}/controlusenetdownload")))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "operation": "delete",
            "usenet_id": id.parse::<u64>().unwrap_or_default(),
        }))
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn plays_a_cached_release_and_leaves_others_alone() -> anyhow::Result<()> {
        let nzb = "https://indexer.test/1.nzb?apikey=k";
        let hash = md5_hex(nzb.as_bytes());
        let fake = crate::endpoint::fake::Fake::start("https://api.torbox.app", move |asked| {
            let line = &asked.line;
            let answer = if line.contains(&format!("checkcached?hash={hash}")) {
                serde_json::json!({"success": true, "data": [{"name": "x", "size": 1, "hash": hash}]})
            } else if line.contains("checkcached") {
                serde_json::json!({"success": true, "data": []})
            } else if line.contains("createusenetdownload") {
                serde_json::json!({"success": true, "data": {"usenetdownload_id": 42}})
            } else if line.contains("mylist?id=42") {
                serde_json::json!({"success": true, "data": {"files": [
                    {"id": 1, "name": "Show/readme.nfo", "size": 1},
                    {"id": 7, "name": "Show/Show.S01E02.mkv", "size": 900}]}})
            } else if line.contains("requestdl") && line.contains("file_id=7") {
                serde_json::json!({"success": true, "data": "https://cdn.test/show.mkv"})
            } else {
                serde_json::json!({"success": true})
            };
            (200, answer)
        })
        .await;
        let ready = resolve("tok", nzb, "Show", None, "1:2").await?;
        let ready = ready.ok_or_else(|| anyhow::anyhow!("it is cached"))?;
        assert_eq!(ready.url, "https://cdn.test/show.mkv");
        assert_eq!(ready.file_name, "Show.S01E02.mkv");
        assert_eq!(ready.added.as_deref(), Some("usenet:42"));
        remove("tok", "42").await?;
        assert!(
            fake.asked()
                .last()
                .is_some_and(|a| a.body.contains("\"usenet_id\":42"))
        );

        let before = fake.asked().len();
        let other = resolve("tok", "https://indexer.test/2.nzb", "Other", None, "1:1").await?;
        assert!(other.is_none());
        assert_eq!(fake.asked().len(), before + 1, "nothing is added");
        Ok(())
    }

    #[test]
    fn md5_matches_rfc_1321() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            ),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn spots_nzb_links() {
        assert!(is_nzb(
            "https://x/api?t=get&id=1",
            Some("application/x-nzb")
        ));
        assert!(!is_nzb(
            "https://x/1.torrent",
            Some("application/x-bittorrent")
        ));
        assert!(is_nzb("https://x/get/Show.S01E01.nzb?apikey=k", None));
        assert!(!is_nzb("magnet:?xt=urn:btih:abc", None));
    }

    #[test]
    fn builds_a_multipart_body() {
        let (kind, body) = multipart(
            &[("link", "https://x/1.nzb"), ("add_only_if_cached", "true")],
            "b",
        );
        assert_eq!(kind, "multipart/form-data; boundary=b");
        let text = String::from_utf8(body).unwrap_or_default();
        assert!(text.starts_with(
            "--b\r\nContent-Disposition: form-data; name=\"link\"\r\n\r\nhttps://x/1.nzb\r\n"
        ));
        assert!(text.ends_with("--b--\r\n"));
    }

    #[test]
    fn reads_torbox_usenet_answers() -> anyhow::Result<()> {
        let created: Value = serde_json::from_str(
            r#"{"success":true,"error":null,"detail":"Download started successfully","data":{"hash":"h","usenetdownload_id":42,"auth_id":"a"}}"#,
        )?;
        assert_eq!(created_id(&created), Some(42));
        let listed: Value = serde_json::from_str(
            r#"{"success":true,"data":[{"id":42,"name":"Show.S01E01","files":[{"id":0,"name":"Show.S01E01/Show.S01E01.mkv","size":900},{"id":1,"name":"Show.S01E01/show.nfo","size":1}]}]}"#,
        )?;
        let files = listed_files(&listed);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].id, "0");
        assert_eq!(debrid::choose_file(&files, None, "1:1"), Some(0));
        let single: Value =
            serde_json::from_str(r#"{"data":{"files":[{"id":3,"name":"a.mkv","size":5}]}}"#)?;
        assert_eq!(listed_files(&single).len(), 1);
        let cached: Value =
            serde_json::from_str(r#"{"success":true,"data":[{"name":"x","size":1,"hash":"h"}]}"#)?;
        assert!(debrid::tb_cached(&cached));
        Ok(())
    }
}
