//! DLNA / `UPnP` `AVTransport:1` discovery and playback control.
//!
//! Discovers LAN renderers via SSDP (`M-SEARCH` to `239.255.255.250:1900`),
//! fetches and parses their device description XML, and controls playback
//! using SOAP `AVTransport:1` actions. All HTTP requests are restricted to
//! private/link-local LAN IPv4 addresses with redirects disabled and a
//! 256 KiB response size cap.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use anyhow::{Context as _, anyhow, ensure};
use quick_xml::escape::escape;
use quick_xml::events::{BytesStart, Event};
use tokio::net::UdpSocket;
use tokio::time::{Instant, sleep, timeout_at};

/// SSDP multicast address (`239.255.255.250:1900`).
const SSDP_MULTICAST_ADDR: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900));

/// `UPnP` `AVTransport:1` service type URN.
const AV_TRANSPORT_SERVICE: &str = "urn:schemas-upnp-org:service:AVTransport:1";

/// `UPnP` `RenderingControl:1` service type URN: the volume.
const RENDERING_SERVICE: &str = "urn:schemas-upnp-org:service:RenderingControl:1";

/// Some TVs answer this search more reliably than the service one. Their
/// description is still checked for `AVTransport` before they are listed.
const MEDIA_RENDERER_DEVICE: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";

/// One multicast packet is easily lost on Wi-Fi, so each search goes out
/// this many times, a short gap apart.
const SEARCH_ROUNDS: u32 = 3;
const SEARCH_GAP: Duration = Duration::from_millis(200);

/// Tells a TV that a video can be read from any place. Without it Samsung TVs
/// offer only pause and stop, and refuse every jump.
pub const FEATURES: &str =
    "DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000";

/// The `M-SEARCH` request for one search target.
fn search_request(target: &str) -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\n\
         HOST: 239.255.255.250:1900\r\n\
         MAN: \"ssdp:discover\"\r\n\
         MX: 2\r\n\
         ST: {target}\r\n\
         \r\n"
    )
}

/// Maximum HTTP response body size (256 KiB) for device XML and SOAP replies.
const MAX_RESPONSE_BYTES: usize = 256 * 1024;

/// Timeout for individual HTTP requests to DLNA devices.
const HTTP_TIMEOUT: Duration = Duration::from_secs(3);

/// A discovered DLNA / `UPnP` media renderer supporting `AVTransport:1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DlnaDevice {
    /// Unique Device Name (`UDN`) from the device description or SSDP `USN`.
    pub udn: String,
    /// Human-readable device name (`friendlyName`).
    pub friendly_name: String,
    /// HTTP URL of the device description XML (`LOCATION` header).
    pub location: String,
    /// Resolved HTTP URL for the `AVTransport:1` SOAP control endpoint.
    pub control_url: String,
    /// The same for `RenderingControl:1`, if its volume can be set.
    pub volume_url: Option<String>,
}

/// Playback position and transport state returned by `AVTransport:1`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PositionInfo {
    /// Current playback position in seconds (`RelTime`).
    pub rel_time_secs: f64,
    /// Total media duration in seconds (`TrackDuration`).
    pub duration_secs: f64,
    /// Current transport state (for example `"PLAYING"`, `"PAUSED_PLAYBACK"`, `"STOPPED"`).
    pub transport_state: String,
}

/// Discovers DLNA renderers on the local network via SSDP `M-SEARCH`.
///
/// Sends `M-SEARCH` multicasts (`AVTransport:1` and `MediaRenderer:1`, a few times each),
/// collects responses until `timeout` elapses, and fetches each unique
/// `LOCATION` XML document over private LAN HTTP.
///
/// # Errors
/// Fails if the UDP socket cannot be bound or the SSDP `M-SEARCH` datagram
/// cannot be sent. Individual devices that fail validation, HTTP fetch, or
/// XML parsing are skipped.
pub async fn discover(timeout: Duration) -> anyhow::Result<Vec<DlnaDevice>> {
    let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
        .await
        .context("failed to bind UDP socket for SSDP discovery")?;

    // Answers wait in the socket's buffer while the later rounds go out.
    for round in 0..SEARCH_ROUNDS {
        if round > 0 {
            sleep(SEARCH_GAP).await;
        }
        for target in [AV_TRANSPORT_SERVICE, MEDIA_RENDERER_DEVICE] {
            socket
                .send_to(search_request(target).as_bytes(), SSDP_MULTICAST_ADDR)
                .await
                .context("failed to send SSDP M-SEARCH datagram")?;
        }
    }

    let mut candidates: BTreeMap<String, String> = BTreeMap::new();
    let deadline = Instant::now() + timeout;
    let mut buf = [0_u8; 4096];

    loop {
        match timeout_at(deadline, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, _peer))) => {
                let text = String::from_utf8_lossy(&buf[..len]);
                if let Some((location, usn)) = parse_ssdp_response(&text) {
                    candidates.entry(location).or_insert(usn);
                }
            }
            Ok(Err(err)) => {
                tracing::debug!(error = %err, "SSDP recv_from error");
                break;
            }
            Err(_elapsed) => break,
        }
    }

    let client = build_http_client()?;
    let mut devices = Vec::new();
    let mut seen_controls = HashSet::new();

    for (location, usn) in candidates {
        if !is_private_lan_http(&location) {
            tracing::debug!(location = %location, "skipping non-LAN SSDP location");
            continue;
        }
        let xml = match fetch_limited_get(&client, &location).await {
            Ok(xml) => xml,
            Err(err) => {
                tracing::debug!(location = %location, error = %err, "failed to fetch DLNA description");
                continue;
            }
        };
        let Some(mut device) = parse_device_xml(&xml, &location) else {
            tracing::debug!(location = %location, "device XML missing AVTransport:1 service");
            continue;
        };
        if device.udn.is_empty() && !usn.is_empty() {
            device.udn = usn;
        }
        if seen_controls.insert(device.control_url.clone()) {
            devices.push(device);
        }
    }

    Ok(devices)
}

/// Sets the media URI and DIDL-Lite metadata on an `AVTransport:1` renderer.
///
/// When `subtitle_url` is `Some`, includes a `<sec:CaptionInfoEx sec:type="srt">`
/// element in the DIDL-Lite metadata.
///
/// # Errors
/// Fails if `control_url` is not a private LAN HTTP URL, the HTTP request
/// fails, or the renderer returns a non-success status.
pub async fn set_av_transport_uri(
    control_url: &str,
    media_url: &str,
    title: &str,
    subtitle_url: Option<&str>,
) -> anyhow::Result<()> {
    let caption = subtitle_url.map_or_else(String::new, |sub| {
        format!(
            "<sec:CaptionInfo sec:type=\"srt\">{0}</sec:CaptionInfo>\
             <sec:CaptionInfoEx sec:type=\"srt\">{0}</sec:CaptionInfoEx>\
             <res protocolInfo=\"http-get:*:text/srt:*\">{0}</res>",
            escape(sub)
        )
    });
    // Samsung reads the elements above; others the attributes on the video.
    let caption_of = subtitle_url.map_or_else(String::new, |sub| {
        format!(
            " pv:subtitleFileUri=\"{}\" pv:subtitleFileType=\"SRT\"",
            escape(sub)
        )
    });

    let didl = format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" \
         xmlns:sec=\"http://www.sec.co.kr/\" \
         xmlns:pv=\"http://www.pv.com/pvns/\">\
         <item id=\"0\" parentID=\"-1\" restricted=\"1\">\
         <dc:title>{}</dc:title>\
         <upnp:class>object.item.videoItem</upnp:class>\
         <res protocolInfo=\"http-get:*:{}:{FEATURES}\"{caption_of}>{}</res>\
         {caption}\
         </item>\
         </DIDL-Lite>",
        escape(title),
        mime_type(media_url),
        escape(media_url),
    );

    let body_inner = format!(
        "<InstanceID>0</InstanceID>\
         <CurrentURI>{}</CurrentURI>\
         <CurrentURIMetaData>{}</CurrentURIMetaData>",
        escape(media_url),
        escape(&didl),
    );

    let _resp = soap_call(control_url, "SetAVTransportURI", &body_inner).await?;
    Ok(())
}

/// The type announced for the video at `url`: a TV told an MKV is an MP4 can
/// refuse it, or play it without sound.
fn mime_type(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit('.').next().unwrap_or_default();
    match ext.to_ascii_lowercase().as_str() {
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "ts" | "m2ts" | "mts" => "video/mp2t",
        "mov" => "video/quicktime",
        "wmv" => "video/x-ms-wmv",
        _ => "video/mp4",
    }
}

/// Starts or resumes playback on an `AVTransport:1` renderer.
///
/// # Errors
/// Fails if `control_url` is invalid or the SOAP request fails.
pub async fn play(control_url: &str) -> anyhow::Result<()> {
    let _resp = soap_call(
        control_url,
        "Play",
        "<InstanceID>0</InstanceID><Speed>1</Speed>",
    )
    .await?;
    Ok(())
}

/// Pauses playback on an `AVTransport:1` renderer.
///
/// # Errors
/// Fails if `control_url` is invalid or the SOAP request fails.
pub async fn pause(control_url: &str) -> anyhow::Result<()> {
    let _resp = soap_call(control_url, "Pause", "<InstanceID>0</InstanceID>").await?;
    Ok(())
}

/// Seeks playback to `secs` (`REL_TIME` in `HH:MM:SS` format).
///
/// # Errors
/// Fails if `control_url` is invalid or the SOAP request fails.
pub async fn seek(control_url: &str, secs: f64) -> anyhow::Result<()> {
    let target = format_hms(secs);
    let body_inner =
        format!("<InstanceID>0</InstanceID><Unit>REL_TIME</Unit><Target>{target}</Target>");
    let _resp = soap_call(control_url, "Seek", &body_inner).await?;
    Ok(())
}

/// Stops playback on an `AVTransport:1` renderer.
///
/// # Errors
/// Fails if `control_url` is invalid or the SOAP request fails.
pub async fn stop(control_url: &str) -> anyhow::Result<()> {
    let _resp = soap_call(control_url, "Stop", "<InstanceID>0</InstanceID>").await?;
    Ok(())
}

/// How loud the TV is; `volume_url` is its [`DlnaDevice::volume_url`].
///
/// # Errors
/// Fails if the TV doesn't answer or its answer has no volume.
pub async fn volume(volume_url: &str) -> anyhow::Result<super::Volume> {
    const MASTER: &str = "<InstanceID>0</InstanceID><Channel>Master</Channel>";
    let xml = soap_to(RENDERING_SERVICE, volume_url, "GetVolume", MASTER).await?;
    let level = field(&xml, "CurrentVolume")
        .and_then(|v| v.parse::<u8>().ok())
        .context("no volume in the TV's answer")?;
    // Not every TV can tell whether it is muted.
    let muted = soap_to(RENDERING_SERVICE, volume_url, "GetMute", MASTER)
        .await
        .ok()
        .and_then(|xml| field(&xml, "CurrentMute"))
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    Ok(super::Volume {
        level: level.min(100),
        muted,
    })
}

/// Makes the TV as loud as `to`, asking only for what differs from `from`.
///
/// # Errors
/// Fails if the TV doesn't answer or refuses.
pub async fn set_volume(
    volume_url: &str,
    from: super::Volume,
    to: super::Volume,
) -> anyhow::Result<()> {
    if from.level != to.level {
        let body = format!(
            "<InstanceID>0</InstanceID><Channel>Master</Channel>\
             <DesiredVolume>{}</DesiredVolume>",
            to.level.min(100)
        );
        soap_to(RENDERING_SERVICE, volume_url, "SetVolume", &body).await?;
    }
    if from.muted != to.muted {
        let body = format!(
            "<InstanceID>0</InstanceID><Channel>Master</Channel>\
             <DesiredMute>{}</DesiredMute>",
            u8::from(to.muted)
        );
        soap_to(RENDERING_SERVICE, volume_url, "SetMute", &body).await?;
    }
    Ok(())
}

/// The text of the field `name` in a SOAP answer.
fn field(xml: &str, name: &str) -> Option<String> {
    let mut found = None;
    parse_soap_fields(xml, |n, value| {
        if n == name {
            found = Some(value.trim().to_owned());
        }
    })
    .ok()?;
    found
}

/// Queries the current transport state (`GetTransportInfo`) of an `AVTransport:1` renderer.
///
/// # Errors
/// Fails if `control_url` is invalid, the SOAP request fails, or the XML
/// response does not contain `CurrentTransportState`.
pub async fn get_transport_state(control_url: &str) -> anyhow::Result<String> {
    let resp = soap_call(
        control_url,
        "GetTransportInfo",
        "<InstanceID>0</InstanceID>",
    )
    .await?;
    parse_transport_state_xml(&resp)
}

/// Queries the current position, duration, and transport state of an `AVTransport:1` renderer.
///
/// # Errors
/// Fails if `control_url` is invalid, `GetPositionInfo` fails, or its XML
/// response cannot be parsed.
pub async fn get_position_info(control_url: &str) -> anyhow::Result<PositionInfo> {
    let resp = soap_call(control_url, "GetPositionInfo", "<InstanceID>0</InstanceID>").await?;
    let mut info = parse_position_info_xml(&resp)?;
    if let Ok(state) = get_transport_state(control_url).await {
        info.transport_state = state;
    }
    Ok(info)
}

/// Formats a duration in seconds as `HH:MM:SS`.
///
/// Negative, `NaN`, or infinite values are clamped to `"00:00:00"`.
#[must_use]
pub fn format_hms(secs: f64) -> String {
    let total = if !secs.is_finite() || secs <= 0.0 {
        0_u64
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "value is checked to be finite and positive, and clamped to u64::MAX range"
        )]
        {
            secs.floor().min(359_999.0) as u64
        }
    };
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// Parses an `HH:MM:SS` (or `HH:MM:SS.fff`) timestamp into seconds.
#[must_use]
pub fn parse_hms(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split(':');
    let h: u64 = parts.next()?.parse().ok()?;
    let m: u64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if m >= 60 || !sec.is_finite() || sec < 0.0 || sec >= 60.0 {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "hours and minutes fit well within f64 exact integer range"
    )]
    Some((m as f64).mul_add(60.0, (h as f64) * 3600.0) + sec)
}

/// Returns `true` if `url` uses plain `http://` and targets a private or
/// link-local IPv4 LAN address (`10.0.0.0/8`, `172.16.0.0/12`,
/// `192.168.0.0/16`, or `169.254.0.0/16`).
///
/// Rejects `https://`, loopback (`127.0.0.0/8`), public IPs, hostnames, IPv6
/// literals, and URLs with embedded credentials.
#[must_use]
pub fn is_private_lan_http(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let Ok(ip) = host.parse::<Ipv4Addr>() else {
        return false;
    };
    ip.is_private() || ip.is_link_local()
}

/// Parses a `UPnP` device description XML document and extracts the
/// `AVTransport:1` [`DlnaDevice`], resolving relative `controlURL`s against
/// `location` and validating the result with [`is_private_lan_http`].
#[must_use]
pub fn parse_device_xml(xml: &str, location: &str) -> Option<DlnaDevice> {
    let base_url = reqwest::Url::parse(location).ok()?;
    let mut reader = quick_xml::Reader::from_str(xml);

    let mut friendly_name = String::new();
    let mut udn = String::new();
    let mut av_control_raw: Option<String> = None;
    let mut volume_raw: Option<String> = None;

    let mut in_service = false;
    let mut service_type = String::new();
    let mut service_control = String::new();
    let mut text = String::new();

    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                if local_name(&tag) == "service" {
                    in_service = true;
                    service_type.clear();
                    service_control.clear();
                }
                text.clear();
            }
            Event::Text(part) => {
                let decoded = part.xml10_content().ok()?;
                text.push_str(&decoded);
            }
            Event::CData(part) => {
                text.push_str(&String::from_utf8_lossy(&part));
            }
            Event::GeneralRef(entity) => {
                let name = entity.decode().ok()?;
                if let Some(c) = entity.resolve_char_ref().ok()? {
                    text.push(c);
                } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(&name) {
                    text.push_str(s);
                }
            }
            Event::End(tag) => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).into_owned();
                let value = text.trim();
                if in_service {
                    match name.as_str() {
                        "serviceType" => value.clone_into(&mut service_type),
                        "controlURL" => value.clone_into(&mut service_control),
                        "service" => {
                            if service_type == AV_TRANSPORT_SERVICE
                                && !service_control.is_empty()
                                && av_control_raw.is_none()
                            {
                                av_control_raw = Some(service_control.clone());
                            }
                            if service_type == RENDERING_SERVICE && !service_control.is_empty() {
                                volume_raw.get_or_insert_with(|| service_control.clone());
                            }
                            in_service = false;
                        }
                        _ => {}
                    }
                } else {
                    match name.as_str() {
                        "friendlyName" if friendly_name.is_empty() && !value.is_empty() => {
                            value.clone_into(&mut friendly_name);
                        }
                        "UDN" if udn.is_empty() && !value.is_empty() => {
                            value.clone_into(&mut udn);
                        }
                        _ => {}
                    }
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }

    let raw_control = av_control_raw?;
    let resolved_control = base_url.join(raw_control.trim()).ok()?.to_string();
    if !is_private_lan_http(&resolved_control) {
        return None;
    }
    // Samsung TVs put "[TV]" before their name.
    let friendly_name = friendly_name.trim_start_matches("[TV]").trim().to_owned();
    if friendly_name.is_empty() {
        return None;
    }
    let volume_url = volume_raw
        .and_then(|raw| base_url.join(raw.trim()).ok())
        .map(|url| url.to_string())
        .filter(|url| is_private_lan_http(url));

    Some(DlnaDevice {
        udn,
        friendly_name,
        location: location.to_owned(),
        control_url: resolved_control,
        volume_url,
    })
}

/// Parses a SOAP `GetPositionInfoResponse` XML body into a [`PositionInfo`].
///
/// # Errors
/// Fails if the XML is malformed, contains a SOAP `Fault`, or lacks both
/// `RelTime` and `TrackDuration`.
pub fn parse_position_info_xml(xml: &str) -> anyhow::Result<PositionInfo> {
    let mut rel_time: Option<String> = None;
    let mut track_duration: Option<String> = None;
    let mut fault: Option<String> = None;

    parse_soap_fields(xml, |name, value| match name {
        "RelTime" => rel_time = Some(value.to_owned()),
        "TrackDuration" => track_duration = Some(value.to_owned()),
        "faultstring" | "errorDescription" if fault.is_none() && !value.is_empty() => {
            fault = Some(value.to_owned());
        }
        _ => {}
    })?;

    if let Some(msg) = fault {
        return Err(anyhow!("SOAP fault in GetPositionInfo: {msg}"));
    }
    if rel_time.is_none() && track_duration.is_none() {
        return Err(anyhow!(
            "GetPositionInfo response missing RelTime and TrackDuration"
        ));
    }

    Ok(PositionInfo {
        rel_time_secs: rel_time.as_deref().and_then(parse_hms).unwrap_or(0.0),
        duration_secs: track_duration.as_deref().and_then(parse_hms).unwrap_or(0.0),
        transport_state: String::new(),
    })
}

/// Parses a SOAP `GetTransportInfoResponse` XML body and returns `CurrentTransportState`.
///
/// # Errors
/// Fails if the XML is malformed, contains a SOAP `Fault`, or lacks a
/// non-empty `CurrentTransportState`.
pub fn parse_transport_state_xml(xml: &str) -> anyhow::Result<String> {
    let mut state: Option<String> = None;
    let mut fault: Option<String> = None;

    parse_soap_fields(xml, |name, value| match name {
        "CurrentTransportState" if !value.is_empty() => state = Some(value.to_owned()),
        "faultstring" | "errorDescription" if fault.is_none() && !value.is_empty() => {
            fault = Some(value.to_owned());
        }
        _ => {}
    })?;

    if let Some(msg) = fault {
        return Err(anyhow!("SOAP fault in GetTransportInfo: {msg}"));
    }
    state.ok_or_else(|| anyhow!("GetTransportInfo response missing CurrentTransportState"))
}

/// Wraps `body_inner` in a SOAP 1.1 envelope for the given `action` of `service`.
#[must_use]
pub fn build_soap_envelope(service: &str, action: &str, body_inner: &str) -> String {
    let mut out = String::with_capacity(256 + body_inner.len());
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>");
    let _ = write!(
        out,
        "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body>\
         <u:{action} xmlns:u=\"{service}\">\
         {body_inner}\
         </u:{action}>\
         </s:Body>\
         </s:Envelope>"
    );
    out
}

/// Extracts `(location, usn)` from an SSDP `M-SEARCH` response packet.
fn parse_ssdp_response(packet: &str) -> Option<(String, String)> {
    let mut location: Option<String> = None;
    let mut usn = String::new();

    for line in packet.lines() {
        let Some((name, val)) = line.split_once(':') else {
            continue;
        };
        let key = name.trim();
        let val = val.trim();
        if key.eq_ignore_ascii_case("location") && !val.is_empty() {
            location = Some(val.to_owned());
        } else if key.eq_ignore_ascii_case("usn") && !val.is_empty() {
            val.clone_into(&mut usn);
        }
    }

    location.map(|loc| (loc, usn))
}

/// Builds a `reqwest::Client` with redirects disabled and a 3-second timeout.
fn build_http_client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HTTP_TIMEOUT)
        .build()
        .context("failed to build DLNA HTTP client")
}

/// Performs a bounded HTTP GET (`<= 256 KiB`) after validating `is_private_lan_http`.
async fn fetch_limited_get(client: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    ensure!(is_private_lan_http(url), "refusing non-LAN DLNA URL: {url}");
    let resp = client.get(url).send().await?;
    read_limited_response(resp).await
}

/// Sends a SOAP `AVTransport:1` action to `control_url` and returns the bounded response XML.
async fn soap_call(control_url: &str, action: &str, body_inner: &str) -> anyhow::Result<String> {
    soap_to(AV_TRANSPORT_SERVICE, control_url, action, body_inner).await
}

/// Sends an `action` of any `service` to its `control_url`.
async fn soap_to(
    service: &str,
    control_url: &str,
    action: &str,
    body_inner: &str,
) -> anyhow::Result<String> {
    ensure!(
        is_private_lan_http(control_url),
        "refusing non-LAN DLNA control URL: {control_url}"
    );
    let client = build_http_client()?;
    let envelope = build_soap_envelope(service, action, body_inner);
    let soap_action = format!("\"{service}#{action}\"");

    let resp = client
        .post(control_url)
        .header(reqwest::header::CONTENT_TYPE, "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", soap_action)
        .body(envelope)
        .send()
        .await
        .with_context(|| format!("SOAP {action} request failed"))?;

    read_limited_response(resp).await
}

/// What a device's error answer says: its `UPnP` code and words, else its start.
fn fault_text(body: &str) -> String {
    let tag = |name: &str| {
        let (_, rest) = body.split_once(&format!("<{name}>"))?;
        rest.split_once('<').map(|(value, _)| value.trim())
    };
    tag("errorCode").map_or_else(
        || body.chars().take(200).collect(),
        |code| format!("{code} {}", tag("errorDescription").unwrap_or_default()),
    )
}

/// Reads a `reqwest::Response` up to [`MAX_RESPONSE_BYTES`] and ensures 2xx status.
async fn read_limited_response(mut resp: reqwest::Response) -> anyhow::Result<String> {
    let status = resp.status();
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
    {
        return Err(anyhow!("DLNA response exceeds 256 KiB limit"));
    }

    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(anyhow!("DLNA response exceeds 256 KiB limit"));
        }
        body.extend_from_slice(&chunk);
    }

    let text = String::from_utf8_lossy(&body).into_owned();
    ensure!(
        status.is_success(),
        "DLNA HTTP error {status}: {}",
        fault_text(&text)
    );
    Ok(text)
}

/// Extracts the local tag name (without namespace prefix) from a `quick_xml` start tag.
fn local_name(tag: &BytesStart<'_>) -> String {
    String::from_utf8_lossy(tag.local_name().as_ref()).into_owned()
}

/// Walks an XML document and invokes `on_element(local_name, trimmed_text)` on each closing tag.
fn parse_soap_fields(xml: &str, mut on_element: impl FnMut(&str, &str)) -> anyhow::Result<()> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut text = String::new();
    loop {
        match reader.read_event()? {
            Event::Start(_) => text.clear(),
            Event::Text(part) => {
                text.push_str(&part.xml10_content()?);
            }
            Event::CData(part) => {
                text.push_str(&String::from_utf8_lossy(&part));
            }
            Event::GeneralRef(entity) => {
                let name = entity.decode()?;
                if let Some(c) = entity.resolve_char_ref()? {
                    text.push(c);
                } else if let Some(s) = quick_xml::escape::resolve_predefined_entity(&name) {
                    text.push_str(s);
                }
            }
            Event::End(tag) => {
                let name = String::from_utf8_lossy(tag.local_name().as_ref()).into_owned();
                on_element(&name, text.trim());
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_field_of_an_answer() {
        let xml = "<s:Envelope><s:Body><u:GetVolumeResponse>\
            <CurrentVolume>17</CurrentVolume></u:GetVolumeResponse></s:Body></s:Envelope>";
        assert_eq!(field(xml, "CurrentVolume").as_deref(), Some("17"));
        assert_eq!(field(xml, "CurrentMute"), None);
    }

    #[test]
    fn a_refusal_shows_the_code_and_words() {
        let body = "<s:Fault><detail><UPnPError><errorCode>701</errorCode>\
            <errorDescription>Transition not available</errorDescription></UPnPError>";
        assert_eq!(fault_text(body), "701 Transition not available");
        assert_eq!(fault_text("Not found"), "Not found");
    }

    #[test]
    fn tells_the_tv_what_it_gets() {
        let url = "http://192.168.1.2:80/stream/1/0/Show.S01E01.MKV?token=a.b";
        assert_eq!(mime_type(url), "video/x-matroska");
        assert_eq!(mime_type("http://192.168.1.2/film"), "video/mp4");
    }

    #[test]
    fn format_hms_handles_standard_and_edge_cases() {
        assert_eq!(format_hms(0.0), "00:00:00");
        assert_eq!(format_hms(-5.0), "00:00:00");
        assert_eq!(format_hms(f64::NAN), "00:00:00");
        assert_eq!(format_hms(f64::INFINITY), "00:00:00");
        assert_eq!(format_hms(59.9), "00:00:59");
        assert_eq!(format_hms(60.0), "00:01:00");
        assert_eq!(format_hms(3661.0), "01:01:01");
        assert_eq!(format_hms(36_000.0), "10:00:00");
    }

    #[test]
    fn parse_hms_parses_valid_and_rejects_invalid() {
        assert_eq!(parse_hms("00:00:00"), Some(0.0));
        assert_eq!(parse_hms("01:01:01"), Some(3661.0));
        assert_eq!(parse_hms("00:05:30.5"), Some(330.5));
        assert_eq!(parse_hms("  02:10:00  "), Some(7800.0));
        assert_eq!(parse_hms(""), None);
        assert_eq!(parse_hms("NOT_IMPLEMENTED"), None);
        assert_eq!(parse_hms("01:60:00"), None);
        assert_eq!(parse_hms("01:00:60"), None);
        assert_eq!(parse_hms("01:02"), None);
        assert_eq!(parse_hms("01:02:03:04"), None);
    }

    #[test]
    fn is_private_lan_http_enforces_lan_ipv4_http_only() {
        assert!(is_private_lan_http("http://192.168.1.50:1400/desc.xml"));
        assert!(is_private_lan_http("http://10.0.0.12:8080/control"));
        assert!(is_private_lan_http("http://172.16.5.4/avtransport"));
        assert!(is_private_lan_http("http://169.254.10.20:9000/"));

        assert!(!is_private_lan_http("https://192.168.1.50:1400/desc.xml"));
        assert!(!is_private_lan_http("http://127.0.0.1:1400/desc.xml"));
        assert!(!is_private_lan_http("http://8.8.8.8/desc.xml"));
        assert!(!is_private_lan_http("http://localhost:1400/desc.xml"));
        assert!(!is_private_lan_http("http://tv.local/desc.xml"));
        assert!(!is_private_lan_http("http://[::1]:1400/desc.xml"));
        assert!(!is_private_lan_http("http://[fe80::1]:1400/desc.xml"));
        assert!(!is_private_lan_http(
            "http://user:pass@192.168.1.50/desc.xml"
        ));
        assert!(!is_private_lan_http("not a url"));
    }

    #[test]
    fn parse_device_xml_extracts_av_transport_and_resolves_relative_url() -> anyhow::Result<()> {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <device>
    <friendlyName>Living Room &amp; TV</friendlyName>
    <UDN>uuid:abc-123</UDN>
    <serviceList>
      <service>
        <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
        <controlURL>/upnp/control/RenderingControl1</controlURL>
      </service>
      <service>
        <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
        <controlURL>/upnp/control/AVTransport1</controlURL>
      </service>
    </serviceList>
  </device>
</root>"#;

        let location = "http://192.168.1.50:1400/xml/device.xml";
        let dev =
            parse_device_xml(xml, location).ok_or_else(|| anyhow!("expected valid DlnaDevice"))?;

        assert_eq!(dev.udn, "uuid:abc-123");
        assert_eq!(dev.friendly_name, "Living Room & TV");
        assert_eq!(dev.location, location);
        assert_eq!(
            dev.control_url,
            "http://192.168.1.50:1400/upnp/control/AVTransport1"
        );
        assert_eq!(
            dev.volume_url.as_deref(),
            Some("http://192.168.1.50:1400/upnp/control/RenderingControl1")
        );
        let samsung = xml.replace("Living Room", "[TV] Living Room");
        let named = parse_device_xml(&samsung, location).map(|d| d.friendly_name);
        assert_eq!(named.as_deref(), Some("Living Room & TV"));
        Ok(())
    }

    #[test]
    fn parse_device_xml_rejects_public_or_missing_av_transport() {
        let xml_public = r"<root><device>
            <friendlyName>TV</friendlyName>
            <UDN>uuid:1</UDN>
            <serviceList><service>
                <serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
                <controlURL>http://8.8.8.8/control</controlURL>
            </service></serviceList>
        </device></root>";
        assert!(parse_device_xml(xml_public, "http://192.168.1.50/desc.xml").is_none());

        let xml_no_av = r"<root><device>
            <friendlyName>Speaker</friendlyName>
            <UDN>uuid:2</UDN>
            <serviceList><service>
                <serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
                <controlURL>/rc</controlURL>
            </service></serviceList>
        </device></root>";
        assert!(parse_device_xml(xml_no_av, "http://192.168.1.50/desc.xml").is_none());
    }

    #[test]
    fn parse_position_info_xml_parses_times_and_rejects_faults() -> anyhow::Result<()> {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
  <s:Body>
    <u:GetPositionInfoResponse xmlns:u="urn:schemas-upnp-org:service:AVTransport:1">
      <Track>1</Track>
      <TrackDuration>01:30:00</TrackDuration>
      <RelTime>00:12:34</RelTime>
    </u:GetPositionInfoResponse>
  </s:Body>
</s:Envelope>"#;

        let info = parse_position_info_xml(xml)?;
        assert!((info.duration_secs - 5400.0).abs() < f64::EPSILON);
        assert!((info.rel_time_secs - 754.0).abs() < f64::EPSILON);
        assert_eq!(info.transport_state, "");

        let fault_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><s:Fault><faultstring>UPnPError</faultstring></s:Fault></s:Body>
        </s:Envelope>"#;
        assert!(parse_position_info_xml(fault_xml).is_err());
        Ok(())
    }

    #[test]
    fn parse_transport_state_xml_extracts_state() -> anyhow::Result<()> {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
  <s:Body>
    <u:GetTransportInfoResponse xmlns:u="urn:schemas-upnp-org:service:AVTransport:1">
      <CurrentTransportState>PLAYING</CurrentTransportState>
      <CurrentTransportStatus>OK</CurrentTransportStatus>
    </u:GetTransportInfoResponse>
  </s:Body>
</s:Envelope>"#;

        assert_eq!(parse_transport_state_xml(xml)?, "PLAYING");
        assert!(parse_transport_state_xml("<root/>").is_err());
        Ok(())
    }

    #[test]
    fn build_soap_envelope_wraps_action_and_body() {
        let env = build_soap_envelope(
            AV_TRANSPORT_SERVICE,
            "Play",
            "<InstanceID>0</InstanceID><Speed>1</Speed>",
        );
        assert!(env.contains("<u:Play xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">"));
        assert!(env.contains("<InstanceID>0</InstanceID><Speed>1</Speed>"));
        assert!(env.contains("</u:Play>"));
        assert!(env.contains("http://schemas.xmlsoap.org/soap/envelope/"));
    }

    #[test]
    fn parse_ssdp_response_is_case_insensitive() {
        let pkt = "HTTP/1.1 200 OK\r\n\
                   CACHE-CONTROL: max-age=1800\r\n\
                   location: http://192.168.1.42:8008/ssdp/device-desc.xml\r\n\
                   USN: uuid:1234::urn:schemas-upnp-org:service:AVTransport:1\r\n\r\n";
        let parsed = parse_ssdp_response(pkt);
        assert_eq!(
            parsed,
            Some((
                "http://192.168.1.42:8008/ssdp/device-desc.xml".to_owned(),
                "uuid:1234::urn:schemas-upnp-org:service:AVTransport:1".to_owned(),
            ))
        );
    }
}
