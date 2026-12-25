//! `MyAnimeList` (<https://myanimelist.net>): move the viewer's list forward
//! when they finish an episode (`D1`).
//!
//! OAuth 2 with PKCE and no client secret, so nothing secret ships in the
//! binary. MAL accepts only the `plain` challenge method, so the challenge is
//! the verifier itself. The viewer approves in the browser and pastes back the
//! address MAL sends them to; the code in it is exchanged for tokens.

use std::time::Duration;

use anyhow::Context as _;
use serde::Deserialize;

use super::{ListUpdate, MalAuth};

const AUTHORIZE: &str = "https://myanimelist.net/v1/oauth2/authorize";
const TOKEN: &str = "https://myanimelist.net/v1/oauth2/token";
const API: &str = "https://api.myanimelist.net/v2";
const USER_AGENT: &str = concat!("Sajilo v", env!("CARGO_PKG_VERSION"));

/// Characters a PKCE verifier may use (RFC 7636 "unreserved").
const UNRESERVED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

/// Resolves the MAL client id: the viewer's own, else one built in.
#[must_use]
pub fn client_id(override_id: &str) -> Option<String> {
    let own = override_id.trim();
    if !own.is_empty() {
        return Some(own.to_owned());
    }
    option_env!("SAJILO_MAL_CLIENT_ID")
        .map(str::to_owned)
        .filter(|id| !id.is_empty())
}

/// A sign-in in progress: the verifier to send with the code, and the state
/// that must come back unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// PKCE verifier (and, with `plain`, the challenge).
    pub verifier: String,
    /// Anti-forgery state echoed by MAL.
    pub state: String,
}

/// Maps random bytes onto `len` unreserved characters.
#[must_use]
pub fn verifier_from(bytes: &[u8], len: usize) -> String {
    bytes
        .iter()
        .cycle()
        .take(len)
        .map(|b| char::from(UNRESERVED[usize::from(*b) % UNRESERVED.len()]))
        .collect()
}

/// Starts a sign-in with fresh random values.
///
/// # Errors
/// Fails when the system has no randomness to give.
pub fn start() -> anyhow::Result<Pending> {
    let mut bytes = [0u8; 96];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(Pending {
        verifier: verifier_from(&bytes[..64], 64),
        state: verifier_from(&bytes[64..], 24),
    })
}

/// The page where the viewer approves Sajilo.
#[must_use]
pub fn authorize_url(client_id: &str, pending: &Pending) -> String {
    format!(
        "{AUTHORIZE}?response_type=code&client_id={client_id}&code_challenge={}\
         &code_challenge_method=plain&state={}",
        pending.verifier, pending.state
    )
}

/// The code from what the viewer pasted: the redirect address (whose `state`
/// must match), or the bare code.
///
/// # Errors
/// Fails when the state doesn't match or there is no code.
pub fn code_from_paste(pasted: &str, pending: &Pending) -> anyhow::Result<String> {
    let text = pasted.trim();
    if !text.contains("code=") {
        anyhow::ensure!(
            !text.is_empty() && !text.contains(char::is_whitespace),
            "paste the address MyAnimeList sent you to"
        );
        return Ok(text.to_owned());
    }
    let query = text.split_once('?').map_or(text, |(_, q)| q);
    let mut code = None;
    let mut state = None;
    for pair in query.split(['&', '#']) {
        match pair.split_once('=') {
            Some(("code", v)) => code = Some(v.to_owned()),
            Some(("state", v)) => state = Some(v),
            _ => {}
        }
    }
    anyhow::ensure!(
        state.is_none_or(|s| s == pending.state),
        "that sign-in was for another attempt; start again"
    );
    code.filter(|c| !c.is_empty())
        .context("no code in what was pasted")
}

#[derive(Debug, Deserialize)]
struct TokenReply {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

fn auth_from(reply: TokenReply, client_id: &str, now: u64) -> MalAuth {
    MalAuth {
        access_token: reply.access_token,
        refresh_token: reply.refresh_token,
        expires_at: now.saturating_add(reply.expires_in),
        client_id: client_id.to_owned(),
    }
}

fn http() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(15))
        .build()?)
}

async fn token_request(form: &[(&str, &str)]) -> anyhow::Result<TokenReply> {
    http()?
        .post(crate::endpoint::at(TOKEN))
        .form(form)
        .send()
        .await
        .context("contacting MyAnimeList")?
        .error_for_status()?
        .json()
        .await
        .context("reading MyAnimeList's tokens")
}

/// Exchanges the pasted code for tokens.
///
/// # Errors
/// Fails on network errors or a rejected code.
pub async fn exchange(
    client_id: &str,
    code: &str,
    pending: &Pending,
    now: u64,
) -> anyhow::Result<MalAuth> {
    let reply = token_request(&[
        ("client_id", client_id),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", &pending.verifier),
    ])
    .await?;
    Ok(auth_from(reply, client_id, now))
}

/// Gets a new access token with the refresh token.
///
/// # Errors
/// Fails on network errors or a rejected refresh token.
pub async fn refresh(client_id: &str, auth: &MalAuth, now: u64) -> anyhow::Result<MalAuth> {
    let reply = token_request(&[
        ("client_id", client_id),
        ("grant_type", "refresh_token"),
        ("refresh_token", &auth.refresh_token),
    ])
    .await?;
    Ok(MalAuth {
        client_id: auth.client_id.clone(),
        ..auth_from(reply, client_id, now)
    })
}

/// Whether the access token needs refreshing (within a day of expiry).
#[must_use]
pub const fn needs_refresh(auth: &MalAuth, now: u64) -> bool {
    auth.expires_at.saturating_sub(now) < 24 * 60 * 60
}

/// The viewer's progress on an anime (0 when not on their list) and its
/// episode count (`None` when unknown, which MAL sends as 0).
///
/// # Errors
/// Fails when the body isn't the expected JSON.
pub fn parse_list_state(body: &str) -> anyhow::Result<(u32, Option<u32>)> {
    let value: serde_json::Value = serde_json::from_str(body)?;
    let read = |path: &str| {
        value
            .pointer(path)
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    Ok((
        read("/my_list_status/num_episodes_watched").unwrap_or(0),
        read("/num_episodes").filter(|n| *n > 0),
    ))
}

/// Moves the viewer's list entry for `mal_id` forward to `episode`.
///
/// # Errors
/// Fails on network errors, a rejected token or an unreadable answer.
pub async fn record_episode(token: &str, mal_id: u64, episode: u32) -> anyhow::Result<ListUpdate> {
    let client = http()?;
    let body = client
        .get(crate::endpoint::at(&format!("{API}/anime/{mal_id}")))
        .query(&[("fields", "num_episodes,my_list_status")])
        .bearer_auth(token)
        .send()
        .await
        .context("contacting MyAnimeList")?
        .error_for_status()?
        .text()
        .await?;
    let (progress, total) = parse_list_state(&body)?;
    let update = super::list_update(progress, episode, total);
    let (watched, status) = match update {
        ListUpdate::Skip => return Ok(update),
        ListUpdate::Watching(n) => (n, "watching"),
        ListUpdate::Completed(n) => (n, "completed"),
    };
    client
        .patch(crate::endpoint::at(&format!(
            "{API}/anime/{mal_id}/my_list_status"
        )))
        .bearer_auth(token)
        .form(&[
            ("status", status.to_owned()),
            ("num_watched_episodes", watched.to_string()),
        ])
        .send()
        .await
        .context("contacting MyAnimeList")?
        .error_for_status()?;
    Ok(update)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> Pending {
        Pending {
            verifier: "v".repeat(64),
            state: "st4te".to_owned(),
        }
    }

    #[tokio::test]
    async fn signs_in_and_moves_the_list_forward() -> anyhow::Result<()> {
        let tokens = crate::endpoint::fake::Fake::start("https://myanimelist.net", |_| {
            let token = serde_json::json!({
                "access_token": "a", "refresh_token": "r", "expires_in": 100
            });
            (200, token)
        })
        .await;
        let fake = crate::endpoint::fake::Fake::start("https://api.myanimelist.net", |_| {
            let state = serde_json::json!({
                "num_episodes": 12, "my_list_status": {"num_episodes_watched": 11}
            });
            (200, state)
        })
        .await;
        let auth = exchange("cid", "code", &pending(), 1000).await?;
        assert_eq!(auth.expires_at, 1100);
        assert!(needs_refresh(&auth, 1000));
        let auth = refresh("cid", &auth, 2000).await?;
        assert_eq!(auth.expires_at, 2100);
        assert!(tokens.asked()[1].body.contains("grant_type=refresh_token"));

        assert_eq!(record_episode("a", 5, 11).await?, ListUpdate::Skip);
        let sent = fake.asked().len();
        assert_eq!(record_episode("a", 5, 12).await?, ListUpdate::Completed(12));
        let asked = fake.asked();
        assert_eq!(asked.len(), sent + 2);
        assert!(asked[sent + 1].line.starts_with("PATCH "));
        assert!(asked[sent + 1].body.contains("num_watched_episodes=12"));
        Ok(())
    }

    #[test]
    fn verifiers_use_only_unreserved_characters() {
        let bytes: Vec<u8> = (0..=255).collect();
        let v = verifier_from(&bytes, 128);
        assert_eq!(v.len(), 128);
        assert!(v.bytes().all(|b| UNRESERVED.contains(&b)));
        let fresh = start().map(|p| p.verifier.len()).unwrap_or_default();
        assert_eq!(fresh, 64);
    }

    #[test]
    fn authorize_url_uses_plain_pkce() {
        let url = authorize_url("cid", &pending());
        assert!(url.starts_with(
            "https://myanimelist.net/v1/oauth2/authorize?response_type=code&client_id=cid"
        ));
        assert!(url.contains("code_challenge_method=plain"));
        assert!(url.contains(&format!("code_challenge={}", "v".repeat(64))));
        assert!(url.ends_with("state=st4te"));
    }

    #[test]
    fn reads_the_code_from_a_pasted_address() -> anyhow::Result<()> {
        let p = pending();
        assert_eq!(
            code_from_paste("http://localhost/?code=abc123&state=st4te", &p)?,
            "abc123"
        );
        assert_eq!(code_from_paste("abc123", &p)?, "abc123");
        assert!(code_from_paste("http://localhost/?code=abc&state=other", &p).is_err());
        assert!(code_from_paste("   ", &p).is_err());
        Ok(())
    }

    #[test]
    fn reads_list_state() -> anyhow::Result<()> {
        let on = r#"{"id":1,"title":"x","num_episodes":12,"my_list_status":{"status":"watching","num_episodes_watched":4}}"#;
        assert_eq!(parse_list_state(on)?, (4, Some(12)));
        let off = r#"{"id":1,"title":"x","num_episodes":0}"#;
        assert_eq!(parse_list_state(off)?, (0, None));
        Ok(())
    }

    #[test]
    fn refreshes_a_day_before_expiry() {
        let auth = MalAuth {
            expires_at: 100_000,
            ..MalAuth::default()
        };
        assert!(!needs_refresh(&auth, 0));
        assert!(needs_refresh(&auth, 100_000 - 3600));
    }

    #[test]
    fn token_reply_becomes_auth() -> anyhow::Result<()> {
        let reply: TokenReply = serde_json::from_str(
            r#"{"token_type":"Bearer","expires_in":2678400,"access_token":"a","refresh_token":"r"}"#,
        )?;
        let auth = auth_from(reply, "cid", 10);
        assert_eq!(auth.expires_at, 2_678_410);
        assert_eq!(auth.refresh_token, "r");
        Ok(())
    }
}
