//! Linking two devices with a six-digit PIN instead of a scanned code.
//!
//! One device shows the PIN, the other looks through the home network for it
//! and asks. What the asker gets back is the same [`Code`] a scan gives, locked
//! with a key both sides work out from the PIN with SPAKE2: whoever listens in
//! learns nothing to try PINs against, and whoever asks gets one guess for each
//! question. After [`TRIES`] wrong ones the PIN stops working.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use spake2::{Ed25519Group, Identity, Password, Spake2};

use crate::linked::{self, Code};

/// Where a device showing a PIN is asked.
pub const PATH: &str = "/linked/pin";

/// How many digits a PIN has.
pub const DIGITS: usize = 6;

/// Questions answered for one PIN.
const TRIES: u8 = 5;

/// Bytes of a SPAKE2 message in this group.
const HELLO_LEN: usize = 33;

/// The longest answer worth reading.
const MAX_ANSWER: u64 = 4096;

/// A PIN on show, and what it gives.
pub struct Shown {
    /// The digits.
    pub pin: String,
    /// The link they stand for: see [`Code::url`].
    pub url: String,
    /// How many more questions are answered.
    pub tries: u8,
}

/// The PIN on show now, shared with the door.
pub type Offer = Arc<Mutex<Option<Shown>>>;

impl Shown {
    /// A new PIN for `url`.
    ///
    /// # Errors
    /// Fails when the system has no randomness to give.
    pub fn new(url: String) -> anyhow::Result<Self> {
        Ok(Self {
            pin: new_pin()?,
            url,
            tries: TRIES,
        })
    }
}

fn new_pin() -> anyhow::Result<String> {
    let all = 10_u32.pow(6);
    // Numbers past the last whole million would make some PINs likelier.
    let fair = u32::MAX - u32::MAX % all;
    loop {
        let n = u32::from_le_bytes(linked::random()?);
        if n < fair {
            return Ok(format!("{:06}", n % all));
        }
    }
}

/// The digits in what a viewer typed, if they make a PIN.
#[must_use]
pub fn clean(typed: &str) -> Option<String> {
    let only_digits = typed
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_whitespace() || c == '-');
    let pin: String = typed.chars().filter(char::is_ascii_digit).collect();
    (only_digits && pin.len() == DIGITS).then_some(pin)
}

fn sides() -> (Identity, Identity) {
    (
        Identity::new(b"sajilo asks"),
        Identity::new(b"sajilo shows"),
    )
}

/// Each key locks one message, so its number is always the first.
fn lock(key: &[u8]) -> anyhow::Result<(LessSafeKey, Nonce)> {
    let key = UnboundKey::new(&CHACHA20_POLY1305, key).map_err(|_| anyhow::anyhow!("not a key"))?;
    Ok((
        LessSafeKey::new(key),
        Nonce::assume_unique_for_key([0; NONCE_LEN]),
    ))
}

/// Answers a device that asks with `question`; `None` while no PIN is shown.
/// Whether it had the right one shows only to itself.
#[must_use]
pub fn answer(offer: &Offer, question: &[u8]) -> Option<Vec<u8>> {
    let (pin, url) = offer
        .lock()
        .ok()?
        .as_mut()
        .filter(|shown| shown.tries > 0)
        .map(|shown| {
            shown.tries -= 1;
            (shown.pin.clone(), shown.url.clone())
        })?;
    let (asks, shows) = sides();
    let (state, mut out) =
        Spake2::<Ed25519Group>::start_b(&Password::new(pin.as_bytes()), &asks, &shows);
    let key = state.finish(question).ok()?;
    let mut body = url.into_bytes();
    let (key, nonce) = lock(&key).ok()?;
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut body)
        .ok()?;
    out.extend_from_slice(&body);
    Some(out)
}

/// Looks for the device showing `pin` on the networks this one is on, and gets
/// its code. `not_here` is this device's own door.
///
/// # Errors
/// Fails when no device shows a PIN, or none shows this one.
pub async fn find(
    http: &reqwest::Client,
    pin: &str,
    not_here: Option<u16>,
) -> anyhow::Result<Code> {
    let own = linked::own_addresses();
    let mut wrong = false;
    for port in linked::KNOWN_PORTS {
        let mut places: Vec<SocketAddr> = linked::neighbours(&own, port);
        // Another Sajilo on this very machine.
        if not_here != Some(port) {
            places.push(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        }
        for at in linked::listening(places).await {
            match ask(http, at, pin).await {
                Ok(Some(code)) => return Ok(code),
                Ok(None) => wrong = true,
                Err(e) => tracing::debug!(error = format!("{e:#}"), "no PIN there"),
            }
        }
    }
    anyhow::ensure!(!wrong, "That PIN isn't right. Check it and try again.");
    anyhow::bail!("No device showing a PIN was found. Are both on the same Wi-Fi?")
}

/// Asks the device at `at`. `None` when it shows another PIN.
///
/// # Errors
/// Fails when it shows none or doesn't answer.
pub async fn ask(
    http: &reqwest::Client,
    at: SocketAddr,
    pin: &str,
) -> anyhow::Result<Option<Code>> {
    let (asks, shows) = sides();
    let (state, hello) =
        Spake2::<Ed25519Group>::start_a(&Password::new(pin.as_bytes()), &asks, &shows);
    let response = http
        .post(format!("http://{at}{PATH}"))
        .body(hello)
        .send()
        .await?
        .error_for_status()?;
    anyhow::ensure!(
        response.content_length().is_some_and(|n| n <= MAX_ANSWER),
        "too long for an answer"
    );
    let answer = response.bytes().await?;
    let (hello, body) = answer.split_at_checked(HELLO_LEN).context("too short")?;
    let key = state
        .finish(hello)
        .map_err(|e| anyhow::anyhow!("no answer to a PIN: {e:?}"))?;
    let (key, nonce) = lock(&key)?;
    let mut body = body.to_vec();
    let Ok(url) = key.open_in_place(nonce, Aad::empty(), &mut body) else {
        return Ok(None);
    };
    let mut code = Code::parse(std::str::from_utf8(url)?).context("not a code")?;
    // It is surely at the address that just answered.
    code.addresses.retain(|a| *a != at);
    code.addresses.insert(0, at);
    Ok(Some(code))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "a failed step fails the test")]
mod tests {
    use super::*;

    #[test]
    fn a_pin_is_six_digits_however_it_is_typed() {
        for _ in 0..50 {
            let pin = new_pin().unwrap();
            assert_eq!(clean(&pin), Some(pin));
        }
        assert_eq!(clean(" 012 345 ").as_deref(), Some("012345"));
        assert_eq!(clean("12345"), None);
        assert_eq!(clean("12a3456"), None);
    }

    #[tokio::test]
    async fn the_right_pin_gives_the_code_and_wrong_ones_run_out() -> anyhow::Result<()> {
        let offer = Offer::default();
        let (visits, _kept) = tokio::sync::mpsc::channel(1);
        let door = linked::open_door(linked::Keys::default(), Arc::clone(&offer), visits).await?;
        let at = SocketAddr::from(([127, 0, 0, 1], door.port));
        let http = linked::client()?;
        assert!(ask(&http, at, "123456").await.is_err(), "none is shown");

        let code = Code::new("Computer", true, vec![at])?;
        let mut shown = Shown::new(code.url())?;
        shown.pin = "123456".to_owned();
        *offer.lock().unwrap() = Some(shown);
        assert_eq!(ask(&http, at, "123456").await?, Some(code));
        for _ in 1..TRIES {
            assert_eq!(ask(&http, at, "654321").await?, None);
        }
        let too_late = ask(&http, at, "123456").await;
        assert!(too_late.is_err(), "it stops after {TRIES} questions");
        Ok(())
    }
}
