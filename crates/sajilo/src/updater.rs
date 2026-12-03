//! Runs update checks and installs off the UI thread and keeps their state for the
//! update banner and the Settings page.

use std::sync::{Arc, Mutex, OnceLock};

use eframe::egui;
use torrent::update::{self, Installed, Release};

/// The running version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set when an update was installed; `main` starts it after the app has closed and
/// saved its library.
pub static RELAUNCH: OnceLock<Installed> = OnceLock::new();

#[derive(Clone, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Installing(Release),
    /// Installed; the app should close so the new version can start.
    Ready,
    Failed {
        message: String,
        page_url: Option<String>,
    },
}

pub struct Updater {
    state: Arc<Mutex<State>>,
    /// The viewer chose "Later" on the banner for this session.
    pub dismissed: bool,
    /// The automatic check on start has been started.
    pub auto_checked: bool,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::Idle)),
            dismissed: false,
            auto_checked: false,
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().map_or(State::Idle, |state| state.clone())
    }

    fn set(state: &Mutex<State>, value: State) {
        if let Ok(mut state) = state.lock() {
            *state = value;
        }
    }

    /// Whether the automatic check should run: release builds, or any build with
    /// `SAJILO_UPDATE_CHECK` set (for trying the updater during development).
    pub fn auto_check_allowed() -> bool {
        !cfg!(debug_assertions) || std::env::var_os("SAJILO_UPDATE_CHECK").is_some()
    }

    /// Asks GitHub for a newer release in the background.
    pub fn check(&mut self, ctx: &egui::Context) {
        if matches!(
            self.state(),
            State::Checking | State::Installing(_) | State::Ready
        ) {
            return;
        }
        self.dismissed = false;
        Self::set(&self.state, State::Checking);
        let (state, ctx) = (self.state.clone(), ctx.clone());
        spawn(move || async move {
            let next = match update::check(VERSION).await {
                Ok(Some(release)) => State::Available(release),
                Ok(None) => State::UpToDate,
                Err(e) => {
                    tracing::warn!(error = format!("{e:#}"), "update check");
                    State::Failed {
                        message: "Couldn't check for updates. Are you online?".to_owned(),
                        page_url: None,
                    }
                }
            };
            Self::set(&state, next);
            ctx.request_repaint();
        });
    }

    /// Downloads and installs `release` in the background.
    pub fn install(&self, ctx: &egui::Context, release: Release) {
        Self::set(&self.state, State::Installing(release.clone()));
        let (state, ctx) = (self.state.clone(), ctx.clone());
        spawn(move || async move {
            let next = match update::download_and_install(&release).await {
                Ok(installed) => {
                    let _already_set_is_fine = RELAUNCH.set(installed);
                    State::Ready
                }
                Err(e) => {
                    tracing::warn!(error = format!("{e:#}"), "installing update");
                    State::Failed {
                        message: format!("The update couldn't be installed: {e:#}"),
                        page_url: Some(release.page_url.clone()),
                    }
                }
            };
            Self::set(&state, next);
            ctx.request_repaint();
        });
    }
}

/// Runs an async job on its own small runtime thread.
pub fn spawn<F, Fut>(job: F)
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()>,
{
    std::thread::spawn(move || {
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(job()),
            Err(e) => tracing::warn!(error = %e, "updater runtime"),
        }
    });
}
