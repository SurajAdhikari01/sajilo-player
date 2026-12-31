//! The viewer's own devices, linked to each other once by a scanned code.
//!
//! Linked devices meet every few seconds while both are open and on the same
//! network: one posts a [`Meet`] to the other, which answers with its own. In
//! it go the changes the other hasn't seen (see [`crate::device_sync`]), what
//! plays right now, and which videos are wanted. Everything is encrypted with a
//! key only the two of them know, made when they were linked.
//!
//! No name is announced on the network: phones may not without a special
//! permission. Each remembers where the others were last, and looks through
//! its own network for one that moved.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::Context as _;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::device_sync::Change;
use crate::link_pin::{self, Offer};

/// Whether a video can be carried on from another device.
///
/// That is the button for it, and playing the other device's copy first. Off
/// until a picture has been seen to come up on the second device; places in
/// videos are shared either way.
pub const CARRY_ON: bool = false;

/// The ports tried in turn. A device that moved is looked for on the first.
const PORTS: [u16; 3] = [47_626, 47_627, 0];

/// Where a device showing a PIN is looked for.
pub const KNOWN_PORTS: [u16; 2] = [PORTS[0], PORTS[1]];

/// Where a device is met.
const PATH: &str = "/linked/meet";

/// The first meeting carries a whole library.
const MAX_BODY: usize = 64 * 1024 * 1024;

/// Bytes of a link's id, which goes ahead of every message.
const ID_LEN: usize = 16;

/// How long a scanned code works.
pub const CODE_LASTS_SECS: u64 = 10 * 60;

/// How long an unlinked device is still told so.
const REMEMBER_GONE_SECS: u64 = 30 * 24 * 60 * 60;

/// One device linked to this one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    /// The link's id, the same on both; hex.
    pub id: String,
    /// The key both have; hex.
    pub key: String,
    /// What the other device calls itself.
    pub name: String,
    /// API keys and accounts go along too.
    pub sign_ins: bool,
    /// Where it was last reached, the best first.
    pub addresses: Vec<SocketAddr>,
    /// The other's ledger, and how far into it this device has read.
    pub read: Mark,
    /// The last number used for a message sent, and seen in one received: each
    /// message has a higher one, so that none can be played back.
    pub sent: u64,
    /// See [`Self::sent`].
    pub heard: u64,
    /// When the two last met; 0 until they have.
    pub met_at: u64,
    /// When this device was unlinked here; it is told, then forgotten.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gone_at: Option<u64>,
    /// Until when the code that made it can be scanned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_until: Option<u64>,
}

/// A place in a ledger.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// Which ledger: a new one starts counting again.
    pub ledger: u64,
    /// Its count.
    pub seq: u64,
}

/// This device's links, saved as `links.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Links {
    /// The links, oldest first.
    pub links: Vec<Link>,
}

impl Links {
    /// Reads the links at `path`; none when there is no such file.
    ///
    /// # Errors
    /// Fails when the file can't be read or isn't a list of links.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("reading linked devices"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("reading linked devices"),
        }
    }

    /// Writes them to `path`, readable by the viewer's own account alone.
    ///
    /// # Errors
    /// Fails when the file can't be written.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        write_private(path, &serde_json::to_vec(self)?)
    }

    /// The device linked by `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Link> {
        self.links.iter().find(|l| l.id == id)
    }

    /// As [`Self::get`], to change it.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Link> {
        self.links.iter_mut().find(|l| l.id == id)
    }

    /// The devices linked now: met at least once, and not unlinked.
    pub fn linked(&self) -> impl Iterator<Item = &Link> {
        self.links
            .iter()
            .filter(|l| l.gone_at.is_none() && l.met_at > 0)
    }

    /// Drops codes nobody scanned in time and devices that had long enough to
    /// hear they were unlinked. Returns whether any went.
    pub fn tidy(&mut self, now: u64) -> bool {
        let before = self.links.len();
        self.links.retain(|l| {
            let unused = l.met_at == 0 && l.open_until.is_some_and(|until| until < now);
            let told = l.gone_at.is_some_and(|at| at + REMEMBER_GONE_SECS < now);
            !unused && !told
        });
        self.links.len() != before
    }
}

/// Writes a file only the viewer's account may read, in one step.
///
/// # Errors
/// Fails when it can't be written.
pub fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp)
        .with_context(|| format!("writing {}", tmp.display()))?;
    file.write_all(bytes)?;
    drop(file);
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

/// What a code says: scanned by the other device, or typed in as a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// See [`Link::id`].
    pub id: String,
    /// See [`Link::key`].
    pub key: String,
    /// The name of the device showing it.
    pub name: String,
    /// API keys and accounts go along too.
    pub sign_ins: bool,
    /// Where that device is.
    pub addresses: Vec<SocketAddr>,
}

impl Code {
    /// A new code for a device named `name` at `addresses`.
    ///
    /// # Errors
    /// Fails when the system has no randomness to give.
    pub fn new(name: &str, sign_ins: bool, addresses: Vec<SocketAddr>) -> anyhow::Result<Self> {
        Ok(Self {
            id: hex(&random::<ID_LEN>()?),
            key: hex(&random::<32>()?),
            name: name.to_owned(),
            sign_ins,
            addresses,
        })
    }

    /// The link the code holds.
    #[must_use]
    pub fn url(&self) -> String {
        let at: Vec<String> = self.addresses.iter().map(ToString::to_string).collect();
        format!(
            "{}://link/{}?k={}&s={}&a={}&n={}",
            crate::deeplink::SCHEME,
            self.id,
            self.key,
            u8::from(self.sign_ins),
            at.join(","),
            crate::deeplink::encode(&self.name),
        )
    }

    /// Reads a link made by [`Self::url`]; `None` for anything else.
    #[must_use]
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url
            .trim()
            .strip_prefix(crate::deeplink::SCHEME)?
            .strip_prefix("://link/")?;
        let (id, query) = rest.split_once('?')?;
        let field = |name: &str| {
            query
                .split('&')
                .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
        };
        let key = field("k")?;
        (unhex::<ID_LEN>(id).is_some() && unhex::<32>(key).is_some()).then_some(())?;
        let addresses: Vec<SocketAddr> = field("a")?
            .split(',')
            .filter_map(|a| a.parse().ok())
            .filter(|a: &SocketAddr| is_home(a.ip()))
            .take(8)
            .collect();
        (!addresses.is_empty()).then_some(())?;
        let name = crate::deeplink::decode(field("n").unwrap_or_default());
        Some(Self {
            id: id.to_owned(),
            key: key.to_owned(),
            name: clean_name(&name.unwrap_or_default()),
            sign_ins: field("s") == Some("1"),
            addresses,
        })
    }

    /// The link it makes on this device. On the one showing the code it works
    /// `until` then.
    #[must_use]
    pub fn link(self, until: Option<u64>) -> Link {
        Link {
            id: self.id,
            key: self.key,
            // The device showing the code learns the other's name later.
            name: if until.is_some() {
                String::new()
            } else {
                self.name
            },
            sign_ins: self.sign_ins,
            addresses: if until.is_some() {
                Vec::new()
            } else {
                self.addresses
            },
            open_until: until,
            ..Link::default()
        }
    }
}

/// A name from another device, short and on one line.
#[must_use]
pub fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    let name = name.trim();
    if name.is_empty() { "Sajilo" } else { name }.to_owned()
}

/// What this device calls itself to the others.
#[must_use]
pub fn device_name() -> String {
    let kind = if cfg!(target_os = "ios") {
        "iPhone"
    } else if cfg!(target_os = "android") {
        "Android phone"
    } else if cfg!(target_os = "macos") {
        "Mac"
    } else if cfg!(windows) {
        "Windows PC"
    } else {
        "Linux PC"
    };
    kind.to_owned()
}

/// What two linked devices tell each other when they meet. Fields a version
/// doesn't know are left alone, and missing ones are as in [`Meet::default`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meet {
    /// The number of this message; an answer has the question's.
    pub n: u64,
    /// The sender's name.
    pub name: String,
    /// The port the sender is met at.
    pub port: u16,
    /// The port its torrents are at.
    pub torrent_port: Option<u16>,
    /// How far the sender has read the receiver's ledger.
    pub read: Mark,
    /// How far the sender's ledger goes, with `changes` read.
    pub upto: Mark,
    /// What is new for the receiver.
    pub changes: Vec<Change>,
    /// What plays on the sender.
    pub playing: Option<Playing>,
    /// Torrents the sender is playing, by info hash: the receiver shares what
    /// it has of them.
    pub want: Vec<String>,
    /// The receiver should pause: its viewer carries on at the sender.
    pub take_over: bool,
    /// The sender unlinked the receiver.
    pub gone: bool,
}

/// What plays on a device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playing {
    /// The profile watching.
    pub profile: String,
    /// The title, by the id devices share.
    pub title_id: String,
    /// `movie`, or `season:episode`.
    pub video_key: String,
    /// The title's name.
    pub name: String,
    /// `S01E02`, or nothing for a film.
    pub episode: String,
    /// A wide picture, else a poster.
    pub picture: Option<String>,
    /// Seconds from the start.
    pub position: f64,
    /// Its length, 0 until known.
    pub duration: f64,
    /// It is paused.
    pub paused: bool,
}

/// Encrypts `message` for the device linked by `id` with `key`.
///
/// `answer` keeps a question from being passed off as an answer.
///
/// # Errors
/// Fails when the key is no key or there is no randomness.
pub fn seal(id: &str, key: &str, answer: bool, message: &Meet) -> anyhow::Result<Vec<u8>> {
    let id = unhex::<ID_LEN>(id).context("not a link")?;
    let nonce = random::<NONCE_LEN>()?;
    let mut body = serde_json::to_vec(message)?;
    lock_key(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(about(&id, answer)),
            &mut body,
        )
        .map_err(|_| anyhow::anyhow!("encrypting for a linked device"))?;
    let mut out = Vec::with_capacity(ID_LEN + NONCE_LEN + body.len());
    out.extend_from_slice(&id);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

/// The link a sealed message is for.
#[must_use]
pub fn addressee(sealed: &[u8]) -> Option<String> {
    sealed.get(..ID_LEN).map(hex)
}

/// Opens what [`seal`] made.
///
/// # Errors
/// Fails unless it was made with this key, by the side it should be from.
pub fn open(key: &str, answer: bool, sealed: &[u8]) -> anyhow::Result<Meet> {
    let (id, rest) = sealed.split_first_chunk::<ID_LEN>().context("too short")?;
    let (nonce, body) = rest.split_first_chunk::<NONCE_LEN>().context("too short")?;
    let mut body = body.to_vec();
    let plain = lock_key(key)?
        .open_in_place(
            Nonce::assume_unique_for_key(*nonce),
            Aad::from(about(id, answer)),
            &mut body,
        )
        .map_err(|_| anyhow::anyhow!("not from the linked device"))?;
    serde_json::from_slice(plain).context("reading what a linked device said")
}

fn about(id: &[u8; ID_LEN], answer: bool) -> [u8; ID_LEN + 1] {
    let mut out = [u8::from(answer); ID_LEN + 1];
    out[..ID_LEN].copy_from_slice(id);
    out
}

fn lock_key(key: &str) -> anyhow::Result<LessSafeKey> {
    let raw = unhex::<32>(key).context("not a key")?;
    let key =
        UnboundKey::new(&CHACHA20_POLY1305, &raw).map_err(|_| anyhow::anyhow!("not a key"))?;
    Ok(LessSafeKey::new(key))
}

/// Fresh random bytes.
///
/// # Errors
/// Fails when the system has none to give.
pub fn random<const N: usize>() -> anyhow::Result<[u8; N]> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    (text.len() == N * 2 && text.is_ascii()).then_some(())?;
    let mut out = [0_u8; N];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Whether `ip` can only be a device at home, never one on the internet.
#[must_use]
pub const fn is_home(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// Keys of the devices that may knock, by link id.
pub type Keys = Arc<RwLock<HashMap<String, String>>>;

/// Someone linked said something; the answer goes back the same way.
pub struct Visit {
    /// Which link.
    pub link: String,
    /// Where they are.
    pub from: IpAddr,
    /// What they said.
    pub meet: Meet,
    /// Where the answer goes.
    pub answer: oneshot::Sender<Meet>,
}

/// Where other devices reach this one, for as long as it is kept.
pub struct Door {
    /// The port it is at.
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Door {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
struct Porter {
    keys: Keys,
    offer: Offer,
    visits: mpsc::Sender<Visit>,
}

/// Opens the door to devices whose key is in `keys`, and to one that knows the
/// PIN in `offer`.
///
/// # Errors
/// Fails when no port can be had.
pub async fn open_door(
    keys: Keys,
    offer: Offer,
    visits: mpsc::Sender<Visit>,
) -> anyhow::Result<Door> {
    let mut found = None;
    for port in PORTS {
        if let Ok(listener) = tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            found = Some(listener);
            break;
        }
    }
    let listener = found.context("no port for linked devices")?;
    let port = listener.local_addr()?.port();
    let app = Router::new()
        .route(PATH, post(met))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .route(link_pin::PATH, post(asked).layer(DefaultBodyLimit::max(64)))
        .with_state(Porter {
            keys,
            offer,
            visits,
        });
    let task = tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(e) = axum::serve(listener, service).await {
            tracing::error!(error = %e, "linked devices can't reach this one");
        }
    });
    Ok(Door { port, task })
}

/// Someone nearby typed in a PIN.
async fn asked(State(porter): State<Porter>, body: Bytes) -> Response {
    link_pin::answer(&porter.offer, &body).map_or_else(
        || StatusCode::NOT_FOUND.into_response(),
        axum::response::IntoResponse::into_response,
    )
}

async fn met(
    State(porter): State<Porter>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    // The same answer for a stranger and a wrong key: nothing to learn here.
    let refused = StatusCode::NOT_FOUND.into_response();
    let known = addressee(&body).and_then(|id| {
        let key = porter.keys.read().ok()?.get(&id).cloned();
        Some((id, key?))
    });
    let Some((link, key)) = known else {
        return refused;
    };
    let Ok(meet) = open(&key, false, &body) else {
        return refused;
    };
    let (answer, told) = oneshot::channel();
    let visit = Visit {
        link: link.clone(),
        from: from.ip().to_canonical(),
        meet,
        answer,
    };
    if porter.visits.send(visit).await.is_err() {
        return refused;
    }
    let Ok(reply) = told.await else {
        return refused;
    };
    seal(&link, &key, true, &reply).map_or(refused, axum::response::IntoResponse::into_response)
}

/// Says `meet` to the device linked by `link`, at the first of its addresses
/// that answers. Returns that address and the answer.
///
/// # Errors
/// Fails when it isn't at any of them.
pub async fn visit(
    http: &reqwest::Client,
    link: &Link,
    meet: &Meet,
) -> anyhow::Result<(SocketAddr, Meet)> {
    let sealed = Bytes::from(seal(&link.id, &link.key, false, meet)?);
    let mut last = anyhow::anyhow!("nowhere to look");
    for &at in &link.addresses {
        match say(http, link, at, sealed.clone(), meet.n).await {
            Ok(answer) => return Ok((at, answer)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn say(
    http: &reqwest::Client,
    link: &Link,
    at: SocketAddr,
    sealed: Bytes,
    n: u64,
) -> anyhow::Result<Meet> {
    let response = http
        .post(format!("http://{at}{PATH}"))
        .body(sealed)
        .send()
        .await?
        .error_for_status()?;
    let answer = open(&link.key, true, &response.bytes().await?)?;
    anyhow::ensure!(answer.n == n, "an old answer");
    Ok(answer)
}

/// What [`visit`] uses: never through a proxy, and quick to give up on an
/// address nobody is at.
///
/// # Errors
/// Fails when the system can't make one.
pub fn client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(1200))
        .timeout(Duration::from_secs(20))
        .build()
        .context("starting the link to other devices")
}

/// This device's own addresses at home.
#[must_use]
pub fn own_addresses() -> Vec<Ipv4Addr> {
    let mut found: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && !crate::home::discovery::is_virtual(&i.name))
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) if ip.is_private() => Some(ip),
            _ => None,
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Everywhere a linked device could be on the networks this one is on: the
/// addresses that share its first three numbers, at `port`.
#[must_use]
pub fn neighbours(own: &[Ipv4Addr], port: u16) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for ip in own.iter().take(2) {
        let [a, b, c, me] = ip.octets();
        out.extend(
            (1..255)
                .filter(|last| *last != me)
                .map(|last| SocketAddr::from(([a, b, c, last], port))),
        );
    }
    out
}

/// Which of `places` have something listening.
pub async fn listening(places: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let mut found = Vec::new();
    for some in places.chunks(64) {
        let mut knocks = tokio::task::JoinSet::new();
        for &at in some {
            knocks.spawn(async move {
                let knock = tokio::net::TcpStream::connect(at);
                let open = tokio::time::timeout(Duration::from_millis(500), knock).await;
                matches!(open, Ok(Ok(_))).then_some(at)
            });
        }
        while let Some(knock) = knocks.join_next().await {
            found.extend(knock.ok().flatten());
        }
    }
    found
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed step fails the test"
)]
mod tests {
    use super::*;

    fn code() -> Code {
        Code::new(
            "Suraj's Mac & more",
            true,
            vec!["192.168.1.20:47626".parse().unwrap()],
        )
        .unwrap()
    }

    #[test]
    fn a_code_reads_back_as_it_was() {
        let code = code();
        assert_eq!(Code::parse(&code.url()), Some(code.clone()));
        assert_eq!(Code::parse("sajilo://title/tt1?k=movie"), None);
        assert_eq!(Code::parse(&code.url().replace("k=", "k=zz")), None);
    }

    #[test]
    fn a_code_never_points_out_of_the_house() {
        let url = code().url();
        assert_eq!(
            Code::parse(&url.replace("192.168.1.20", "203.0.113.9")),
            None
        );
    }

    #[test]
    fn only_the_linked_device_can_read_or_write() {
        let (one, other) = (code(), code());
        let said = Meet {
            n: 7,
            name: "Phone".to_owned(),
            ..Meet::default()
        };
        let sealed = seal(&one.id, &one.key, false, &said).unwrap();
        assert_eq!(addressee(&sealed), Some(one.id));
        assert_eq!(open(&one.key, false, &sealed).unwrap(), said);
        assert!(open(&other.key, false, &sealed).is_err(), "another key");
        assert!(open(&one.key, true, &sealed).is_err(), "sent back");
        let mut bent = sealed;
        *bent.last_mut().unwrap() ^= 1;
        assert!(open(&one.key, false, &bent).is_err(), "changed on the way");
    }

    #[test]
    fn codes_run_out_and_unlinked_devices_are_told_first() {
        let mut links = Links {
            links: vec![
                Link {
                    id: "unused".to_owned(),
                    open_until: Some(100),
                    ..Link::default()
                },
                Link {
                    id: "linked".to_owned(),
                    open_until: Some(100),
                    met_at: 50,
                    ..Link::default()
                },
                Link {
                    id: "gone".to_owned(),
                    met_at: 50,
                    gone_at: Some(100),
                    ..Link::default()
                },
            ],
        };
        assert!(links.tidy(200));
        let ids = |l: &Links| l.links.iter().map(|l| l.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&links), ["linked", "gone"]);
        assert_eq!(links.linked().count(), 1);
        assert!(links.tidy(101 + REMEMBER_GONE_SECS));
        assert_eq!(ids(&links), ["linked"]);
    }

    #[tokio::test]
    async fn a_visit_is_answered_and_a_stranger_is_not() {
        let known = code();
        let keys: Keys = Arc::default();
        keys.write()
            .unwrap()
            .insert(known.id.clone(), known.key.clone());
        let (tx, mut visits) = mpsc::channel(1);
        let door = open_door(keys, Offer::default(), tx).await.expect("a port");
        tokio::spawn(async move {
            while let Some(visit) = visits.recv().await {
                let n = visit.meet.n;
                let _ = visit.answer.send(Meet {
                    n,
                    name: "Mac".to_owned(),
                    ..Meet::default()
                });
            }
        });
        let at = SocketAddr::from(([127, 0, 0, 1], door.port));
        let http = client().unwrap();
        let hello = Meet {
            n: 3,
            ..Meet::default()
        };
        let mut link = known.link(None);
        link.addresses = vec![at];
        let (from, answer) = visit(&http, &link, &hello).await.expect("an answer");
        assert_eq!((from, answer.name.as_str()), (at, "Mac"));

        let mut stranger = code().link(None);
        stranger.addresses = vec![at];
        assert!(visit(&http, &stranger, &hello).await.is_err());
    }

    #[test]
    fn a_device_that_moved_is_looked_for_nearby() {
        let near = neighbours(&[Ipv4Addr::new(192, 168, 1, 20)], PORTS[0]);
        assert_eq!(near.len(), 253);
        assert!(near.contains(&"192.168.1.44:47626".parse().unwrap()));
        assert!(
            !near
                .iter()
                .any(|a| a.ip() == Ipv4Addr::new(192, 168, 1, 20))
        );
    }
}
