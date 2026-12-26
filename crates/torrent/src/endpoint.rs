//! Where online services are reached.
//!
//! Every request to a fixed service address goes through [`at`]. In the app it
//! changes nothing; in tests it can point a service at a stand-in server, so a
//! whole conversation with it is tested and not just the reading of answers.
//! There is deliberately no setting for it: these requests carry tokens.

/// The address to ask for `url`: itself, outside tests.
#[cfg(not(test))]
pub const fn at(url: &str) -> &str {
    url
}

#[cfg(test)]
pub use fake::at;

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test support")]
pub mod fake {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::extract::Request;
    use axum::http::StatusCode;
    use serde_json::Value;

    thread_local! {
        /// (service address, stand-in address), for this test's thread.
        static MOVED: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    }

    /// The stand-in for `url`. A test that reaches for the real service fails
    /// to connect instead.
    pub fn at(url: &str) -> String {
        MOVED.with_borrow(|moved| {
            moved
                .iter()
                .find_map(|(from, to)| url.strip_prefix(from).map(|rest| format!("{to}{rest}")))
                .unwrap_or_else(|| "http://127.0.0.1:1/no-stand-in".to_owned())
        })
    }

    /// One request a stand-in got.
    #[derive(Debug, Clone)]
    pub struct Asked {
        /// `POST /path?query`.
        pub line: String,
        /// The `Authorization` header.
        pub auth: String,
        pub body: String,
    }

    /// A stand-in service that remembers what it was asked.
    #[derive(Clone, Default)]
    pub struct Fake(Arc<Mutex<Vec<Asked>>>);

    impl Fake {
        /// Stands in for `service` on this thread, answering with `answer`.
        pub async fn start<F>(service: &str, answer: F) -> Self
        where
            F: Fn(&Asked) -> (u16, Value) + Clone + Send + Sync + 'static,
        {
            let fake = Self::default();
            let log = fake.0.clone();
            let app = Router::new().fallback(move |request: Request| {
                let (log, answer) = (log.clone(), answer.clone());
                async move {
                    let (parts, body) = request.into_parts();
                    let bytes = axum::body::to_bytes(body, 1 << 20).await.expect("body");
                    let asked = Asked {
                        line: format!("{} {}", parts.method, parts.uri),
                        auth: parts
                            .headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_owned(),
                        body: String::from_utf8_lossy(&bytes).into_owned(),
                    };
                    let (status, body) = answer(&asked);
                    log.lock().expect("log").push(asked);
                    (
                        StatusCode::from_u16(status).expect("status"),
                        body.as_str()
                            .map_or_else(|| body.to_string(), str::to_owned),
                    )
                }
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let addr = listener.local_addr().expect("address");
            tokio::spawn(async move { axum::serve(listener, app).await });
            MOVED.with_borrow_mut(|m| m.push((service.to_owned(), format!("http://{addr}"))));
            fake
        }

        /// What it was asked so far.
        pub fn asked(&self) -> Vec<Asked> {
            self.0.lock().expect("log").clone()
        }

        /// Whether a request line contains `part`.
        pub fn was_asked(&self, part: &str) -> bool {
            self.asked().iter().any(|a| a.line.contains(part))
        }
    }
}
