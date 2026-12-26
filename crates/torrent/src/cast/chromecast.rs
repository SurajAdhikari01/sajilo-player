//! Casting to Google Cast devices (Chromecast, Google TV, Nest and Cast-enabled
//! TVs) with the Cast v2 protocol.
//!
//! Devices are found with mDNS (`_googlecast._tcp`). A session is a TLS
//! connection to port 8009 (the device's certificate is self-signed, so it is
//! not checked) carrying length-prefixed protobuf `CastMessage`s whose payloads
//! are JSON. Sajilo launches the Default Media Receiver, which plays the LAN
//! stream URL, and then drives it with PLAY/PAUSE/SEEK/STOP while reading its
//! media status for progress sync.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::mpsc;
use tokio_rustls::rustls;

/// The mDNS service Cast devices announce.
const SERVICE: &str = "_googlecast._tcp.local.";
/// Google's Default Media Receiver app.
const DEFAULT_RECEIVER: &str = "CC1AD845";
const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const SENDER: &str = "sender-0";
const RECEIVER: &str = "receiver-0";
/// Largest message a device sends; bigger lengths mean a broken stream.
const MAX_FRAME: usize = 64 * 1024;

/// A Cast device on the local network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromecastDevice {
    /// The device's id from its announcement.
    pub id: String,
    /// The name its owner gave it ("Living Room TV").
    pub name: String,
    /// Model ("Chromecast", "Google TV Streamer", …), when announced.
    pub model: Option<String>,
    /// Where its Cast service listens.
    pub addr: SocketAddr,
}

/// Looks for Cast devices for `timeout`.
///
/// # Errors
/// Fails when mDNS can't start (no network interface).
pub async fn discover(timeout: Duration) -> anyhow::Result<Vec<ChromecastDevice>> {
    tokio::task::spawn_blocking(move || discover_blocking(timeout))
        .await
        .context("Chromecast discovery stopped")?
}

fn discover_blocking(timeout: Duration) -> anyhow::Result<Vec<ChromecastDevice>> {
    let daemon = mdns_sd::ServiceDaemon::new().context("starting mDNS")?;
    let events = daemon.browse(SERVICE).context("looking for Chromecasts")?;
    let until = std::time::Instant::now() + timeout;
    let mut found: Vec<ChromecastDevice> = Vec::new();
    while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
        let Ok(event) = events.recv_timeout(left) else {
            break;
        };
        if let mdns_sd::ServiceEvent::ServiceResolved(info) = event {
            let ip = info
                .get_addresses()
                .iter()
                .map(mdns_sd::ScopedIp::to_ip_addr)
                .find(IpAddr::is_ipv4)
                .or_else(|| {
                    info.get_addresses()
                        .iter()
                        .map(mdns_sd::ScopedIp::to_ip_addr)
                        .next()
                });
            let Some(ip) = ip else {
                continue;
            };
            let txt = |key: &str| info.get_property_val_str(key).map(str::to_owned);
            if let Some(device) = device_from(
                info.get_fullname(),
                txt("id"),
                txt("fn"),
                txt("md"),
                SocketAddr::new(ip, info.get_port()),
            ) && !found.iter().any(|d| d.id == device.id)
            {
                found.push(device);
            }
        }
    }
    let _stopping_is_best_effort = daemon.shutdown();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// A device from its announcement: `fn` is its name and `md` its model.
fn device_from(
    fullname: &str,
    id: Option<String>,
    name: Option<String>,
    model: Option<String>,
    addr: SocketAddr,
) -> Option<ChromecastDevice> {
    let instance = fullname.split('.').next().unwrap_or(fullname);
    let id = id
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| instance.to_owned());
    if id.is_empty() {
        return None;
    }
    let model = model.filter(|s| !s.is_empty());
    let name = name
        .filter(|s| !s.is_empty())
        .or_else(|| model.clone())
        .unwrap_or_else(|| "Chromecast".to_owned());
    Some(ChromecastDevice {
        id,
        name,
        model,
        addr,
    })
}

/// What to play.
#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    /// The stream URL the device fetches (on the LAN).
    pub url: String,
    /// Shown on the TV.
    pub title: String,
    /// A `WebVTT` subtitle URL to show.
    pub subtitles: Option<String>,
    /// Seconds from the start.
    pub start: f64,
}

/// A command for a running session.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// Resume.
    Play,
    /// Pause.
    Pause,
    /// Go to a second.
    Seek(f64),
    /// Play this instead, such as the same video with other subtitles.
    Load(Media),
    /// As loud as this, 0 to 100.
    Volume(u8),
    /// Muted or not.
    Mute(bool),
    /// Stop playing and end the session.
    Stop,
}

/// What the device reports.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Playback position and state.
    Status(MediaStatus),
    /// How loud it is.
    Volume(super::Volume),
    /// The session ended: the video finished, was stopped on the TV, or the
    /// connection dropped (with why, for the viewer).
    Ended(Option<String>),
}

/// The device's media status.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaStatus {
    /// Seconds from the start.
    pub position: f64,
    /// Length, once the device knows it.
    pub duration: Option<f64>,
    /// Paused (buffering counts as playing).
    pub paused: bool,
}

/// A running cast. Dropping it ends the session.
#[derive(Debug)]
pub struct Session {
    controls: mpsc::UnboundedSender<Control>,
}

impl Session {
    /// Sends `control` to the device; ignored once the session has ended.
    pub fn send(&self, control: Control) {
        let _ended_is_fine = self.controls.send(control);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ended_is_fine = self.controls.send(Control::Stop);
    }
}

/// Connects to `addr`, starts the Default Media Receiver and loads `media`.
/// `events` hears status until the session ends.
///
/// # Errors
/// Fails when the device can't be reached, won't start the receiver, or
/// refuses the media (for example a format it can't play).
pub async fn start(
    addr: SocketAddr,
    media: Media,
    events: impl Fn(Event) + Send + Sync + 'static,
) -> anyhow::Result<Session> {
    let stream = tokio::time::timeout(Duration::from_secs(5), connect(addr))
        .await
        .context("the Chromecast didn't answer")??;
    let (reader, writer) = tokio::io::split(stream);
    let (frames_tx, frames) = mpsc::unbounded_channel();
    tokio::spawn(read_frames(reader, frames_tx));
    let mut link = Link {
        writer: Box::new(writer),
        frames,
        last_id: 0,
        transport: RECEIVER.to_owned(),
    };

    link.send(NS_CONNECTION, &json!({"type": "CONNECT"}))
        .await?;
    let launch = json!({"type": "LAUNCH", "appId": DEFAULT_RECEIVER, "requestId": link.next_id()});
    link.send(NS_RECEIVER, &launch).await?;
    let (transport, session_id) = link
        .wait(
            Duration::from_secs(20),
            "start its player",
            |reply| match reply {
                Reply::AppReady { transport, session } => Some((transport, session)),
                _ => None,
            },
        )
        .await?;
    link.transport = transport;

    link.send(NS_CONNECTION, &json!({"type": "CONNECT"}))
        .await?;
    let load = load_request(&media, &session_id, link.next_id());
    link.send(NS_MEDIA, &load).await?;
    let media_session = link
        .wait(
            Duration::from_secs(30),
            "play this video",
            |reply| match reply {
                Reply::Media(Some(id), ..) => Some(id),
                _ => None,
            },
        )
        .await?;

    // Its answer says how loud the device is.
    let status = json!({"type": "GET_STATUS", "requestId": link.next_id()});
    link.send(NS_RECEIVER, &status).await?;

    let (controls, control_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let ended = link
            .run(session_id, media_session, control_rx, &events)
            .await;
        events(Event::Ended(ended));
    });
    Ok(Session { controls })
}

/// The connection to a device, and the app being talked to.
struct Link {
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    frames: mpsc::UnboundedReceiver<(String, String)>,
    last_id: u64,
    /// The app's transport id, or the device itself before the app runs.
    transport: String,
}

const LOST: &str = "Lost the connection to the Chromecast.";

impl Link {
    const fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// Sends to the app (or, for connection, heartbeat and receiver messages,
    /// where the app isn't running yet, to the device).
    async fn send(&mut self, namespace: &str, payload: &Value) -> anyhow::Result<()> {
        let destination = if namespace == NS_HEARTBEAT || namespace == NS_RECEIVER {
            RECEIVER
        } else {
            self.transport.as_str()
        };
        let frame = encode(SENDER, destination, namespace, &payload.to_string());
        self.writer
            .write_all(&frame)
            .await
            .context("talking to the Chromecast")?;
        self.writer
            .flush()
            .await
            .context("talking to the Chromecast")
    }

    /// Answers pings until `want` picks a reply, the device refuses, or
    /// `timeout` passes; `doing` completes "the Chromecast couldn't …".
    async fn wait<T>(
        &mut self,
        timeout: Duration,
        doing: &str,
        mut want: impl FnMut(Reply) -> Option<T>,
    ) -> anyhow::Result<T> {
        let waiting = async {
            loop {
                let (namespace, payload) = self
                    .frames
                    .recv()
                    .await
                    .context("lost the connection to the Chromecast")?;
                match read_reply(&namespace, &payload) {
                    Reply::Ping => self.send(NS_HEARTBEAT, &pong()).await?,
                    Reply::Failed(why) => bail!("the Chromecast couldn't {doing} ({why})"),
                    Reply::Closed => bail!("the Chromecast closed the connection"),
                    reply => {
                        if let Some(found) = want(reply) {
                            return Ok(found);
                        }
                    }
                }
            }
        };
        tokio::time::timeout(timeout, waiting)
            .await
            .with_context(|| format!("the Chromecast didn't {doing} in time"))?
    }

    /// Plays until the video ends, the viewer stops, or the connection drops;
    /// returns why it ended when that's worth telling.
    async fn run(
        mut self,
        session_id: String,
        mut media_session: i64,
        mut controls: mpsc::UnboundedReceiver<Control>,
        events: &(impl Fn(Event) + Send + Sync),
    ) -> Option<String> {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        // The video this one is being replaced with isn't playing yet, so the
        // old one ending is no news.
        let mut loading = false;
        loop {
            tokio::select! {
                frame = self.frames.recv() => {
                    let Some((namespace, payload)) = frame else {
                        return Some(LOST.to_owned());
                    };
                    if let Some(volume) = read_volume(&namespace, &payload) {
                        events(Event::Volume(volume));
                    }
                    match read_reply(&namespace, &payload) {
                        Reply::Ping => {
                            if self.send(NS_HEARTBEAT, &pong()).await.is_err() {
                                return Some(LOST.to_owned());
                            }
                        }
                        Reply::Media(id, Some(_), _) if loading && id == Some(media_session) => {}
                        Reply::Media(id, Some(status), _) => {
                            loading = false;
                            media_session = id.unwrap_or(media_session);
                            events(Event::Status(status));
                        }
                        Reply::Media(id, None, Some(idle))
                            if idle == "INTERRUPTED" || (loading && id == Some(media_session)) => {}
                        Reply::Media(_, None, Some(idle)) => {
                            return (idle == "ERROR")
                                .then(|| "The Chromecast stopped with an error.".to_owned());
                        }
                        Reply::Closed => return None,
                        Reply::Failed(why) if loading && why.starts_with("LOAD_FAILED") => {
                            return Some("The Chromecast couldn't play this video.".to_owned());
                        }
                        Reply::Failed(why) => tracing::debug!(why, "chromecast request failed"),
                        Reply::Media(..) | Reply::AppReady { .. } | Reply::Other => {}
                    }
                }
                control = controls.recv() => {
                    let control = control.unwrap_or(Control::Stop);
                    let id = self.next_id();
                    let (namespace, request) = match &control {
                        Control::Load(media) => {
                            loading = true;
                            (NS_MEDIA, load_request(media, &session_id, id))
                        }
                        Control::Volume(_) | Control::Mute(_) => {
                            (NS_RECEIVER, volume_request(&control, id))
                        }
                        _ => (NS_MEDIA, control_request(&control, media_session, id)),
                    };
                    let sent = self.send(namespace, &request).await;
                    if control == Control::Stop {
                        let _closing_is_best_effort =
                            self.send(NS_CONNECTION, &json!({"type": "CLOSE"})).await;
                        return None;
                    }
                    if sent.is_err() {
                        return Some(LOST.to_owned());
                    }
                }
                _ = tick.tick() => {
                    let status = json!({
                        "type": "GET_STATUS",
                        "requestId": self.next_id(),
                    });
                    if self.send(NS_HEARTBEAT, &json!({"type": "PING"})).await.is_err()
                        || self.send(NS_MEDIA, &status).await.is_err()
                    {
                        return Some(LOST.to_owned());
                    }
                }
            }
        }
    }
}

async fn connect(
    addr: SocketAddr,
) -> anyhow::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .context("setting up TLS")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(DeviceCertificate(provider)))
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr)
        .await
        .context("connecting to the Chromecast")?;
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(rustls::pki_types::ServerName::from(addr.ip()), tcp)
        .await
        .context("securing the connection to the Chromecast")
}

/// Cast devices present a certificate signed by Google's device CA for their
/// own name, not for an address; senders accept it as presented (the
/// connection stays on the LAN and carries only a stream URL).
#[derive(Debug)]
struct DeviceCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for DeviceCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn pong() -> Value {
    json!({"type": "PONG"})
}

/// Reads `(namespace, payload)` messages until the connection closes.
async fn read_frames(
    mut reader: impl AsyncRead + Unpin,
    frames: mpsc::UnboundedSender<(String, String)>,
) {
    loop {
        let mut len = [0u8; 4];
        if reader.read_exact(&mut len).await.is_err() {
            return;
        }
        let len = usize::try_from(u32::from_be_bytes(len)).unwrap_or(usize::MAX);
        if len > MAX_FRAME {
            return;
        }
        let mut body = vec![0u8; len];
        if reader.read_exact(&mut body).await.is_err() {
            return;
        }
        if let Some(message) = decode(&body)
            && frames.send((message.namespace, message.payload)).is_err()
        {
            return;
        }
    }
}

/// The LOAD request for `media`.
fn load_request(media: &Media, session_id: &str, request_id: u64) -> Value {
    let mut item = json!({
        "contentId": media.url,
        "contentUrl": media.url,
        "streamType": "BUFFERED",
        "contentType": content_type(&media.url),
        "metadata": {"metadataType": 0, "title": media.title},
    });
    let mut load = json!({
        "type": "LOAD",
        "requestId": request_id,
        "sessionId": session_id,
        "autoplay": true,
        "currentTime": media.start.max(0.0),
    });
    if let Some(vtt) = &media.subtitles {
        item["tracks"] = json!([{
            "trackId": 1,
            "type": "TEXT",
            "subtype": "SUBTITLES",
            "trackContentId": vtt,
            "trackContentType": "text/vtt",
            "name": "Subtitles",
        }]);
        load["activeTrackIds"] = json!([1]);
    }
    load["media"] = item;
    load
}

fn control_request(control: &Control, media_session: i64, request_id: u64) -> Value {
    let kind = match control {
        Control::Play => "PLAY",
        Control::Pause => "PAUSE",
        Control::Seek(_) => "SEEK",
        // Sent by `load_request` and `volume_request`.
        Control::Load(_) => "LOAD",
        Control::Volume(_) | Control::Mute(_) => "SET_VOLUME",
        Control::Stop => "STOP",
    };
    let mut request =
        json!({"type": kind, "requestId": request_id, "mediaSessionId": media_session});
    if let Control::Seek(at) = control {
        request["currentTime"] = json!(at.max(0.0));
    }
    request
}

/// The volume belongs to the device, not to the video.
fn volume_request(control: &Control, request_id: u64) -> Value {
    let volume = match control {
        Control::Volume(level) => json!({"level": f64::from(*level) / 100.0}),
        Control::Mute(muted) => json!({"muted": muted}),
        _ => json!({}),
    };
    json!({"type": "SET_VOLUME", "requestId": request_id, "volume": volume})
}

/// How loud the device says it is.
fn read_volume(namespace: &str, payload: &str) -> Option<super::Volume> {
    if namespace != NS_RECEIVER {
        return None;
    }
    let message: Value = serde_json::from_str(payload).ok()?;
    let volume = &message["status"]["volume"];
    let level = volume["level"].as_f64()?.clamp(0.0, 1.0) * 100.0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 to 100"
    )]
    let level = level.round() as u8;
    Some(super::Volume {
        level,
        muted: volume["muted"].as_bool().unwrap_or(false),
    })
}

/// The MIME type the receiver needs, from the URL's extension.
fn content_type(url: &str) -> &'static str {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    let ext = path.rsplit('.').next().unwrap_or_default();
    match ext {
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "m3u8" => "application/x-mpegURL",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        _ => "video/mp4",
    }
}

/// A message from the device, as far as Sajilo cares.
#[derive(Debug, PartialEq)]
enum Reply {
    Ping,
    /// The Default Media Receiver runs: talk to it at `transport`.
    AppReady {
        transport: String,
        session: String,
    },
    /// Media status: session id, status while something is loaded, and the
    /// idle reason once it isn't ("FINISHED", "CANCELLED", "ERROR", …).
    Media(Option<i64>, Option<MediaStatus>, Option<String>),
    Failed(String),
    Closed,
    Other,
}

fn read_reply(namespace: &str, payload: &str) -> Reply {
    let Ok(message) = serde_json::from_str::<Value>(payload) else {
        return Reply::Other;
    };
    let kind = message["type"].as_str().unwrap_or_default();
    match (namespace, kind) {
        (NS_HEARTBEAT, "PING") => Reply::Ping,
        (NS_CONNECTION, "CLOSE") => Reply::Closed,
        (NS_RECEIVER, "RECEIVER_STATUS") => message["status"]["applications"]
            .as_array()
            .and_then(|apps| apps.iter().find(|a| a["appId"] == DEFAULT_RECEIVER))
            .and_then(|app| {
                Some(Reply::AppReady {
                    transport: app["transportId"].as_str()?.to_owned(),
                    session: app["sessionId"].as_str()?.to_owned(),
                })
            })
            .unwrap_or(Reply::Other),
        (NS_RECEIVER, "LAUNCH_ERROR") => Reply::Failed(
            message["reason"]
                .as_str()
                .unwrap_or("launch error")
                .to_owned(),
        ),
        (NS_MEDIA, "MEDIA_STATUS") => {
            let Some(status) = message["status"].as_array().and_then(|s| s.first()) else {
                return Reply::Other;
            };
            let id = status["mediaSessionId"].as_i64();
            let state = status["playerState"].as_str().unwrap_or_default();
            if state == "IDLE" {
                let idle = status["idleReason"].as_str().map(str::to_owned);
                return Reply::Media(id, None, idle);
            }
            Reply::Media(
                id,
                Some(MediaStatus {
                    position: status["currentTime"].as_f64().unwrap_or_default(),
                    duration: status["media"]["duration"]
                        .as_f64()
                        .filter(|d| d.is_finite() && *d > 0.0),
                    paused: state == "PAUSED",
                }),
                None,
            )
        }
        (NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST" | "ERROR") => {
            Reply::Failed(
                message["reason"]
                    .as_str()
                    .or_else(|| message["detailedErrorCode"].as_str())
                    .unwrap_or(kind)
                    .to_owned(),
            )
        }
        _ => Reply::Other,
    }
}

/// A `CastMessage` as read off the wire.
#[derive(Debug, PartialEq, Eq)]
struct Message {
    source: String,
    destination: String,
    namespace: String,
    payload: String,
}

/// A length-prefixed `CastMessage` carrying a JSON string payload:
/// `protocol_version = 0` (1), source (2), destination (3), namespace (4),
/// `payload_type = STRING` (5), `payload_utf8` (6).
fn encode(source: &str, destination: &str, namespace: &str, payload: &str) -> Vec<u8> {
    let mut body = vec![0x08, 0x00];
    for (tag, text) in [(0x12, source), (0x1a, destination), (0x22, namespace)] {
        body.push(tag);
        put_varint(&mut body, text.len() as u64);
        body.extend_from_slice(text.as_bytes());
    }
    body.extend_from_slice(&[0x28, 0x00, 0x32]);
    put_varint(&mut body, payload.len() as u64);
    body.extend_from_slice(payload.as_bytes());
    let len = u32::try_from(body.len()).unwrap_or(u32::MAX);
    let mut frame = len.to_be_bytes().to_vec();
    frame.extend(body);
    frame
}

/// Reads a `CastMessage` body; `None` when it isn't one or has no text payload.
fn decode(body: &[u8]) -> Option<Message> {
    let mut at = 0;
    let mut message = Message {
        source: String::new(),
        destination: String::new(),
        namespace: String::new(),
        payload: String::new(),
    };
    while at < body.len() {
        let key = get_varint(body, &mut at)?;
        match key & 7 {
            0 => {
                get_varint(body, &mut at)?;
            }
            2 => {
                let len = usize::try_from(get_varint(body, &mut at)?).ok()?;
                let bytes = body.get(at..at.checked_add(len)?)?;
                at += len;
                let text = || String::from_utf8(bytes.to_vec()).ok();
                match key >> 3 {
                    2 => message.source = text()?,
                    3 => message.destination = text()?,
                    4 => message.namespace = text()?,
                    6 => message.payload = text()?,
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    (!message.namespace.is_empty()).then_some(message)
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(u8::try_from(value & 0x7f).unwrap_or_default() | 0x80);
        value >>= 7;
    }
    out.push(u8::try_from(value).unwrap_or_default());
}

fn get_varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let long = "x".repeat(300);
        let frame = encode(SENDER, RECEIVER, NS_MEDIA, &long);
        let len = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]);
        assert_eq!(len as usize, frame.len() - 4);
        assert_eq!(
            decode(&frame[4..]),
            Some(Message {
                source: SENDER.to_owned(),
                destination: RECEIVER.to_owned(),
                namespace: NS_MEDIA.to_owned(),
                payload: long,
            })
        );
        assert_eq!(decode(&[0x12, 0x05, b'a']), None);
        assert_eq!(decode(&[0x0f]), None);
    }

    #[test]
    fn reads_what_the_device_says() {
        assert_eq!(read_reply(NS_HEARTBEAT, r#"{"type":"PING"}"#), Reply::Ping);
        let receiver = r#"{"type":"RECEIVER_STATUS","status":{"applications":[
            {"appId":"E8C28D3C","transportId":"backdrop","sessionId":"b"},
            {"appId":"CC1AD845","transportId":"web-5","sessionId":"abc-1"}]}}"#;
        assert_eq!(
            read_reply(NS_RECEIVER, receiver),
            Reply::AppReady {
                transport: "web-5".to_owned(),
                session: "abc-1".to_owned()
            }
        );
        let playing = r#"{"type":"MEDIA_STATUS","status":[{"mediaSessionId":3,
            "playerState":"PAUSED","currentTime":61.5,"media":{"duration":1320.0}}]}"#;
        assert_eq!(
            read_reply(NS_MEDIA, playing),
            Reply::Media(
                Some(3),
                Some(MediaStatus {
                    position: 61.5,
                    duration: Some(1320.0),
                    paused: true
                }),
                None
            )
        );
        let done = r#"{"type":"MEDIA_STATUS","status":[{"mediaSessionId":3,
            "playerState":"IDLE","idleReason":"FINISHED"}]}"#;
        assert_eq!(
            read_reply(NS_MEDIA, done),
            Reply::Media(Some(3), None, Some("FINISHED".to_owned()))
        );
        assert_eq!(
            read_reply(NS_MEDIA, r#"{"type":"LOAD_FAILED","requestId":2}"#),
            Reply::Failed("LOAD_FAILED".to_owned())
        );
        assert_eq!(read_reply(NS_MEDIA, "not json"), Reply::Other);
    }

    #[test]
    fn loads_from_the_moment_with_subtitles() {
        let media = Media {
            url: "http://192.168.1.5:8080/stream/1/0/Show.S01E02.mkv?x=1".to_owned(),
            title: "Show — S1E2".to_owned(),
            subtitles: Some("http://192.168.1.5:8080/sub/a.vtt".to_owned()),
            start: 95.0,
        };
        let load = load_request(&media, "abc-1", 7);
        assert_eq!(load["media"]["contentType"], "video/x-matroska");
        assert_eq!(load["currentTime"], 95.0);
        assert_eq!(load["activeTrackIds"], json!([1]));
        assert_eq!(load["media"]["tracks"][0]["trackContentType"], "text/vtt");
        let seek = control_request(&Control::Seek(-4.0), 3, 8);
        assert_eq!(
            seek,
            json!({"type":"SEEK","requestId":8,"mediaSessionId":3,"currentTime":0.0})
        );
        assert_eq!(content_type("http://h/a.MP4"), "video/mp4");
        assert_eq!(content_type("http://h/stream"), "video/mp4");
    }

    #[test]
    fn sets_and_reads_the_volume_of_the_device() {
        let request = volume_request(&Control::Volume(40), 7);
        assert_eq!(request["type"], "SET_VOLUME");
        assert!((request["volume"]["level"].as_f64().unwrap_or_default() - 0.4).abs() < 1e-9);
        let muted = volume_request(&Control::Mute(true), 8);
        assert_eq!(muted["volume"], json!({"muted": true}));
        let said = r#"{"type":"RECEIVER_STATUS","status":{"volume":{"level":0.35,"muted":true}}}"#;
        let volume = super::super::Volume {
            level: 35,
            muted: true,
        };
        assert_eq!(read_volume(NS_RECEIVER, said), Some(volume));
        assert_eq!(read_volume(NS_MEDIA, said), None);
    }

    /// Other subtitles mean loading the video again: the old one ending on the
    /// way must not end the cast.
    #[tokio::test]
    async fn loading_again_keeps_the_cast_going() {
        let (frames_tx, frames) = mpsc::unbounded_channel();
        let link = Link {
            writer: Box::new(tokio::io::sink()),
            frames,
            last_id: 0,
            transport: "app".to_owned(),
        };
        let (controls, control_rx) = mpsc::unbounded_channel();
        let (seen_tx, mut seen) = mpsc::unbounded_channel();
        let running = tokio::spawn(async move {
            link.run("s".to_owned(), 1, control_rx, &move |event| {
                let _ = seen_tx.send(event);
            })
            .await
        });
        let say = |id: i64, state: &str, idle: &str, at: f64| {
            let status = json!({"type": "MEDIA_STATUS", "status": [{
                "mediaSessionId": id, "playerState": state,
                "idleReason": idle, "currentTime": at,
            }]});
            let _ = frames_tx.send((NS_MEDIA.to_owned(), status.to_string()));
        };
        let _ = controls.send(Control::Load(Media {
            url: "http://tv/a.mkv".to_owned(),
            title: "A".to_owned(),
            subtitles: None,
            start: 60.0,
        }));
        tokio::time::sleep(Duration::from_millis(50)).await;
        say(1, "PLAYING", "", 59.0);
        say(1, "IDLE", "INTERRUPTED", 0.0);
        say(2, "PLAYING", "", 60.0);
        let Some(Event::Status(status)) = seen.recv().await else {
            unreachable!("the new video's status");
        };
        assert!((status.position - 60.0).abs() < 0.01, "{status:?}");
        assert!(!running.is_finished());
        say(2, "IDLE", "FINISHED", 0.0);
        assert_eq!(running.await.ok(), Some(None), "the video's own end");
    }

    #[test]
    fn names_devices_from_their_announcement() {
        let addr: SocketAddr = "192.168.1.20:8009"
            .parse()
            .unwrap_or_else(|_| unreachable!());
        let device = device_from(
            "Chromecast-abc._googlecast._tcp.local.",
            None,
            Some("Living Room".to_owned()),
            Some("Chromecast".to_owned()),
            addr,
        );
        assert_eq!(
            device.map(|d| (d.id, d.name)),
            Some(("Chromecast-abc".to_owned(), "Living Room".to_owned()))
        );
        let unnamed = device_from(
            "x._googlecast._tcp.local.",
            Some("id1".to_owned()),
            None,
            None,
            addr,
        );
        assert_eq!(unnamed.map(|d| d.name).as_deref(), Some("Chromecast"));
    }
}
