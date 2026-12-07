//! Self-contained HTML5 web player page for mobile/LAN casting.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Parameters used to render the self-contained HTML5 cast web player page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebPlayerParams {
    /// Media title displayed in the page header and `<title>`.
    pub title: String,
    /// Optional subtitle track label (defaults to `"English"` when `None`).
    pub subtitle_label: Option<String>,
    /// Direct HTTP stream URL for the `<video>` element and external players.
    pub stream_url: String,
    /// Optional `WebVTT` subtitle URL; when `Some`, a `<track>` element is attached.
    pub vtt_url: Option<String>,
    /// Endpoint URL that receives `POST` JSON [`ProgressUpdate`] payloads.
    pub progress_url: String,
    /// Initial playback position in seconds (applied once on `loadedmetadata` if `> 0.5`).
    pub start_secs: f64,
}

/// Playback progress payload posted from the web player back to the host.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ProgressUpdate {
    /// Current playback position in seconds.
    pub position_secs: f64,
    /// Total media duration in seconds.
    pub duration_secs: f64,
    /// Whether playback is currently paused.
    pub paused: bool,
}

const PAGE_STYLE: &str = r#"  <style>
    :root {
      color-scheme: dark;
      --bg: #0c0d10;
      --panel: #161820;
      --border: #262a36;
      --text: #eef1f6;
      --muted: #9aa3b2;
      --accent: #4f8cff;
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      padding: 16px;
      background: var(--bg);
      color: var(--text);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      line-height: 1.45;
    }
    .wrap {
      max-width: 960px;
      margin: 0 auto;
      display: flex;
      flex-direction: column;
      gap: 14px;
    }
    h1 {
      margin: 0;
      font-size: 1.05rem;
      font-weight: 600;
      word-break: break-word;
    }
    video {
      width: 100%;
      max-height: 72vh;
      background: #000;
      border-radius: 10px;
      border: 1px solid var(--border);
    }
    .actions {
      display: flex;
      flex-wrap: wrap;
      gap: 10px;
    }
    .btn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      padding: 10px 14px;
      border-radius: 8px;
      border: 1px solid var(--border);
      background: var(--panel);
      color: var(--text);
      text-decoration: none;
      font-size: 0.9rem;
      font-weight: 500;
      cursor: pointer;
    }
    .btn:hover {
      border-color: var(--accent);
    }
    .note {
      margin: 0;
      color: var(--muted);
      font-size: 0.82rem;
    }
  </style>"#;

/// Renders a self-contained, dark-themed HTML5 `<video>` player page.
///
/// All interpolated strings are escaped for HTML attributes/text and JavaScript
/// string literals. No external stylesheets, scripts, or CDNs are referenced.
#[must_use]
pub fn render_html(params: &WebPlayerParams) -> String {
    let title_html = escape_html(&params.title);
    let stream_url_html = escape_html(&params.stream_url);

    let vlc_target = params
        .stream_url
        .strip_prefix("https://")
        .or_else(|| params.stream_url.strip_prefix("http://"))
        .unwrap_or(&params.stream_url);
    let vlc_href_html = escape_html(&format!("vlc://{vlc_target}"));

    let encoded_stream = percent_encode_uri_component(&params.stream_url);
    let infuse_href_html = escape_html(&format!(
        "infuse://x-callback-url/play?url={encoded_stream}"
    ));

    let track_html = params.vtt_url.as_ref().map_or_else(String::new, |vtt_url| {
        let label = params.subtitle_label.as_deref().unwrap_or("English");
        let label_html = escape_html(label);
        let vtt_html = escape_html(vtt_url);
        format!(
            "\n      <track kind=\"subtitles\" srclang=\"en\" label=\"{label_html}\" src=\"{vtt_html}\" default>"
        )
    });

    let script = render_script(&params.progress_url, &params.stream_url, params.start_secs);

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <title>{title_html}</title>
{PAGE_STYLE}
</head>
<body>
  <main class="wrap">
    <h1>{title_html}</h1>
    <video id="v" controls playsinline preload="metadata" src="{stream_url_html}">{track_html}
    </video>
    <div class="actions">
      <a class="btn" href="{vlc_href_html}">Open in VLC</a>
      <a class="btn" href="{infuse_href_html}">Open in Infuse</a>
      <button class="btn" id="copy-btn" type="button">Copy stream URL</button>
    </div>
    <p class="note">If MKV or HEVC video has no picture or audio in your browser, open the stream in VLC or Infuse.</p>
  </main>
{script}
</body>
</html>
"#
    )
}

fn render_script(progress_url: &str, stream_url: &str, start_secs: f64) -> String {
    let progress_url_js = escape_js_string(progress_url);
    let stream_url_js = escape_js_string(stream_url);
    let start_secs = if start_secs.is_finite() && start_secs > 0.0 {
        start_secs
    } else {
        0.0
    };
    format!(
        r"  <script>
    (function() {{
      var v = document.getElementById('v');
      var copyBtn = document.getElementById('copy-btn');
      var progressUrl = {progress_url_js};
      var streamUrl = {stream_url_js};
      var startSecs = {start_secs:.3};
      var qTime = new URLSearchParams(window.location.search).get('t');
      if (qTime !== null) {{
        var parsedTime = Number(qTime);
        if (Number.isFinite(parsedTime) && parsedTime > 0.5) {{
          startSecs = parsedTime;
        }}
      }}
      var initialSeekDone = false;

      v.addEventListener('loadedmetadata', function() {{
        if (!initialSeekDone && startSecs > 0.5 && Number.isFinite(startSecs)) {{
          initialSeekDone = true;
          v.currentTime = startSecs;
        }}
      }});

      function buildPayload() {{
        return JSON.stringify({{
          position_secs: Number.isFinite(v.currentTime) ? v.currentTime : 0,
          duration_secs: Number.isFinite(v.duration) ? v.duration : 0,
          paused: Boolean(v.paused)
        }});
      }}

      function postProgress() {{
        fetch(progressUrl, {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: buildPayload(),
          keepalive: true
        }}).catch(function() {{}});
      }}

      function sendBeaconProgress() {{
        var payload = buildPayload();
        if (navigator.sendBeacon) {{
          navigator.sendBeacon(
            progressUrl,
            new Blob([payload], {{ type: 'application/json' }})
          );
        }} else {{
          fetch(progressUrl, {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json' }},
            body: payload,
            keepalive: true
          }}).catch(function() {{}});
        }}
      }}

      setInterval(postProgress, 5000);
      v.addEventListener('pause', postProgress);
      document.addEventListener('visibilitychange', function() {{
        if (document.visibilityState === 'hidden') {{
          sendBeaconProgress();
        }}
      }});
      window.addEventListener('pagehide', sendBeaconProgress);

      if (copyBtn) {{
        copyBtn.addEventListener('click', function() {{
          var done = function() {{
            copyBtn.textContent = 'Copied!';
            setTimeout(function() {{
              copyBtn.textContent = 'Copy stream URL';
            }}, 2000);
          }};
          if (navigator.clipboard && navigator.clipboard.writeText) {{
            navigator.clipboard.writeText(streamUrl).then(done).catch(function() {{}});
          }} else {{
            var ta = document.createElement('textarea');
            ta.value = streamUrl;
            ta.setAttribute('readonly', '');
            ta.style.position = 'fixed';
            ta.style.opacity = '0';
            document.body.appendChild(ta);
            ta.select();
            try {{
              document.execCommand('copy');
              done();
            }} catch (_e) {{}}
            document.body.removeChild(ta);
          }}
        }});
      }}
    }})();
  </script>"
    )
}

/// Escapes special HTML characters for safe interpolation in text and attributes.
fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escapes a string as a double-quoted JavaScript string literal, including
/// `<`, `>`, `&`, and line/paragraph separators to prevent `</script>` breakout.
fn escape_js_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Percent-encodes a UTF-8 string using RFC 3986 unreserved characters
/// (`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`) for `encodeURIComponent`-style query values.
fn percent_encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_html_and_renders_params() {
        let params = WebPlayerParams {
            title: "Show <script>alert(\"xss\" & '1')</script>".to_owned(),
            subtitle_label: Some("English <CC>".to_owned()),
            stream_url: "http://192.168.1.10:8080/stream?id=1&tok=abc".to_owned(),
            vtt_url: Some("http://192.168.1.10:8080/subs.vtt?lang=en".to_owned()),
            progress_url: "http://192.168.1.10:8080/progress".to_owned(),
            start_secs: 123.5,
        };

        let html = render_html(&params);

        assert!(!html.contains("<script>alert("));
        assert!(
            html.contains("&lt;script&gt;alert(&quot;xss&quot; &amp; &#39;1&#39;)&lt;/script&gt;")
        );
        assert!(html.contains("<video id=\"v\" controls playsinline"));
        assert!(html.contains("<track kind=\"subtitles\" srclang=\"en\" label=\"English &lt;CC&gt;\" src=\"http://192.168.1.10:8080/subs.vtt?lang=en\" default>"));
        assert!(html.contains("navigator.sendBeacon"));
        assert!(html.contains("visibilitychange"));
        assert!(html.contains("pagehide"));
        assert!(html.contains("vlc://192.168.1.10:8080/stream?id=1&amp;tok=abc"));
        assert!(html.contains("infuse://x-callback-url/play?url=http%3A%2F%2F192.168.1.10%3A8080%2Fstream%3Fid%3D1%26tok%3Dabc"));
        assert!(html.contains("Copy stream URL"));
        assert!(html.contains("setInterval(postProgress, 5000)"));
        assert!(html.contains("URLSearchParams(window.location.search).get('t')"));

        let without_vtt = WebPlayerParams {
            vtt_url: None,
            ..params
        };
        let html_no_vtt = render_html(&without_vtt);
        assert!(!html_no_vtt.contains("<track "));
    }

    #[test]
    fn round_trips_progress_update() -> Result<(), serde_json::Error> {
        let original = ProgressUpdate {
            position_secs: 42.25,
            duration_secs: 1440.5,
            paused: true,
        };

        let json = serde_json::to_string(&original)?;
        let decoded: ProgressUpdate = serde_json::from_str(&json)?;

        assert!((decoded.position_secs - original.position_secs).abs() < f64::EPSILON);
        assert!((decoded.duration_secs - original.duration_secs).abs() < f64::EPSILON);
        assert_eq!(decoded.paused, original.paused);
        Ok(())
    }
}
