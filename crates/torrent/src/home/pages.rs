//! The web app devices load: one page shell, its script and style, an icon
//! and a manifest, so "Add to Home Screen" makes it open like an app.

/// The app's script.
pub const SCRIPT: &str = include_str!("web/app.js");
/// hls.js, which plays the streams in browsers that can't by themselves (all
/// but Safari). Built in, so watching at home needs no internet.
pub const HLS_SCRIPT: &str = include_str!("web/hls.light.min.js");
/// The app's style.
pub const STYLE: &str = include_str!("web/app.css");
/// The home-screen icon.
pub const ICON: &[u8] = include_bytes!("../../assets/sajilo-256.png");

/// `text` safe inside HTML text and attribute values.
#[must_use]
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// The page every route serves; the script draws the rest.
#[must_use]
pub fn shell(server: &str) -> String {
    let name = escape_html(server);
    let version = env!("CARGO_PKG_VERSION");
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="theme-color" content="#0e0f13">
<meta name="color-scheme" content="dark">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
<meta name="apple-mobile-web-app-title" content="{name}">
<link rel="manifest" href="/manifest.webmanifest">
<link rel="icon" href="/icon.png">
<link rel="apple-touch-icon" href="/icon.png">
<link rel="stylesheet" href="/app.css?v={version}">
<title>{name}</title>
</head>
<body>
<main id="app"><div class="boot"><div class="spinner"></div></div></main>
<script src="/app.js?v={version}"></script>
</body>
</html>
"##
    )
}

/// The web app manifest.
#[must_use]
pub fn manifest(server: &str) -> String {
    serde_json::json!({
        "name": server,
        "short_name": server,
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "background_color": "#0e0f13",
        "theme_color": "#0e0f13",
        "icons": [{ "src": "/icon.png", "sizes": "256x256", "type": "image/png", "purpose": "any" }],
    })
    .to_string()
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;

    /// Watching at home works with the internet down.
    #[test]
    fn the_page_loads_nothing_from_elsewhere() {
        assert!(!SCRIPT.contains("https://cdn"));
        assert!(SCRIPT.contains("/hls.js?v=1.7.5") && HLS_SCRIPT.contains("hls.js 1.7.5"));
        assert!(!shell("Home").contains("src=\"http"));
    }

    #[test]
    fn names_are_escaped_in_the_page() {
        let page = shell("<Tom's \"TV\">");
        assert!(page.contains("&lt;Tom&#39;s &quot;TV&quot;&gt;"));
        assert!(!page.contains("<Tom"));
    }

    #[test]
    fn the_manifest_is_json() {
        let value: serde_json::Value =
            serde_json::from_str(&manifest("Sajilo \"Home\"")).expect("json");
        assert_eq!(value["name"], "Sajilo \"Home\"");
        assert_eq!(value["display"], "standalone");
    }

    #[test]
    fn the_icon_is_a_png() {
        assert!(ICON.starts_with(b"\x89PNG"));
    }
}
