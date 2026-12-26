//! Errors in plain words, for the window.
//!
//! A failed request reads "error sending request for url (https://…)". That
//! helps nobody, and the address can hold an API key. The full text still goes
//! to the log, which hides keys.

use std::io::ErrorKind;

/// What went wrong, in words for the viewer: what Sajilo was doing, then the
/// cause, without addresses or system codes.
#[must_use]
pub fn why(error: &anyhow::Error) -> String {
    pieces(error).join(": ")
}

/// Only the cause, for a message that already says what failed.
#[must_use]
pub fn cause(error: &anyhow::Error) -> String {
    pieces(error).pop().unwrap_or_default()
}

fn pieces(error: &anyhow::Error) -> Vec<String> {
    let mut said: Vec<String> = Vec::new();
    for cause in error.chain() {
        let known = cause
            .downcast_ref::<reqwest::Error>()
            .map(of_request)
            .or_else(|| cause.downcast_ref::<std::io::Error>().map(of_io));
        let last = known.is_some();
        let text = known.unwrap_or_else(|| without_addresses(&cause.to_string()));
        if !text.is_empty() && said.last() != Some(&text) {
            said.push(text);
        }
        // Everything below is the same failure in more technical words.
        if last {
            break;
        }
    }
    said
}

/// A failed request.
fn of_request(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return "it took too long to answer. Try again in a moment".to_owned();
    }
    if let Some(status) = error.status() {
        return of_status(status.as_u16());
    }
    if error.is_decode() || error.is_body() {
        return "its answer couldn't be read. Try again in a moment".to_owned();
    }
    if error.is_builder() {
        return "that address isn't valid".to_owned();
    }
    "couldn't connect. Check your internet connection, or the service may be down".to_owned()
}

/// An HTTP error.
fn of_status(code: u16) -> String {
    match code {
        401 | 403 => "it refused. The key or sign-in may be wrong or expired".to_owned(),
        404 | 410 => "it isn't there any more".to_owned(),
        429 => "too many requests. Wait a minute and try again".to_owned(),
        500..=599 => "the service is having trouble. Try again later".to_owned(),
        _ => format!("it answered with error {code}"),
    }
}

/// A failed file or network operation.
fn of_io(error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "the file or folder isn't there",
        ErrorKind::PermissionDenied => "Sajilo isn't allowed to open it",
        ErrorKind::StorageFull => "the disk is full",
        ErrorKind::ReadOnlyFilesystem => "that disk can't be written to",
        ErrorKind::TimedOut => "it took too long to answer. Try again in a moment",
        ErrorKind::ConnectionRefused => "nothing answered at that address",
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => {
            "the connection was cut off"
        }
        ErrorKind::AddrInUse => "another program is using that port",
        ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable | ErrorKind::NetworkDown => {
            "couldn't connect. Check your internet connection"
        }
        _ => {
            let text = without_addresses(&error.to_string());
            return text
                .split(" (os error")
                .next()
                .unwrap_or_default()
                .to_owned();
        }
    }
    .to_owned()
}

/// `text` with every web address cut down to its site: paths and queries can
/// hold keys.
fn without_addresses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest
        .find("http://")
        .into_iter()
        .chain(rest.find("https://"))
        .min()
    {
        out.push_str(&rest[..at]);
        let found = &rest[at..];
        let end = found
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '>'))
            .unwrap_or(found.len());
        let site = reqwest::Url::parse(&found[..end])
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned));
        out.push_str(site.as_deref().unwrap_or("that address"));
        rest = &found[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{of_status, why, without_addresses};
    use anyhow::Context as _;

    #[tokio::test]
    async fn a_failed_request_hides_its_address_and_key() {
        // Nothing listens on port 1.
        let said = reqwest::Client::new()
            .get("http://127.0.0.1:1/3/tv?api_key=secret")
            .send()
            .await
            .context("contacting TMDB")
            .map_or_else(|e| why(&e), |_| String::new());
        assert!(
            said.starts_with("contacting TMDB: couldn't connect"),
            "{said}"
        );
        assert!(
            !said.contains("secret") && !said.contains("127.0.0.1"),
            "{said}"
        );
    }

    #[test]
    fn a_file_error_says_what_is_wrong() {
        let said = std::fs::read("/no/such/file/for/sajilo")
            .context("opening the backup")
            .map_or_else(|e| why(&e), |_| String::new());
        assert_eq!(said, "opening the backup: the file or folder isn't there");
    }

    #[test]
    fn our_own_words_stay() {
        let error = anyhow::anyhow!("this key is for another service").context("signing in");
        assert_eq!(why(&error), "signing in: this key is for another service");
    }

    #[test]
    fn addresses_are_cut_to_their_site() {
        assert_eq!(
            without_addresses("add-on https://a.example/realdebrid=KEY/manifest.json said no"),
            "add-on a.example said no"
        );
        assert_eq!(without_addresses("no address"), "no address");
    }

    #[test]
    fn a_refused_key_says_so() {
        assert!(of_status(401).contains("key or sign-in"));
        assert!(of_status(503).contains("Try again later"));
    }
}
