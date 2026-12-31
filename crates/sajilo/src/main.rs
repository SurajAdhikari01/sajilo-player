//! Sajilo: a desktop player that streams shows from torrents into an mpv window,
//! downloading the next episodes ahead and deleting the ones you have watched.
// Release builds on Windows open no console window next to the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![expect(
    clippy::cast_precision_loss,
    reason = "screen geometry and chart values are far below where f32/f64 lose precision"
)]
#![expect(
    clippy::too_many_lines,
    reason = "egui layout code is long but linear; splitting it scatters one screen across functions"
)]

mod app_icon;
mod artwork;
mod full_screen;
mod gamepad;
mod lid_hold;
mod logging;
mod media_controls;
mod menubar;
mod single_instance;
mod sleep_guard;
mod thumbnails;
mod ui;
mod updater;
mod url_scheme;
mod video;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use clap::Parser;
use tokio::sync::{mpsc, watch};
use torrent::controller::{self, Command, Snapshot};
use torrent::player::Player;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Folder for the library and saved `.torrent` files.
    #[arg(long, env = "SAJILO_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// Run a headless startup and artwork self-test and exit.
    #[arg(long)]
    self_test: bool,
    /// Ignore the laptop's lid until standard input closes (the app starts
    /// itself with this while a TV plays).
    #[arg(long, hide = true)]
    hold_lid: bool,
    /// Magnet links or `.torrent` files to add on start.
    add: Vec<String>,
}

fn default_data_dir() -> PathBuf {
    let home = torrent::library::home_dir();
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map_or_else(|| home.join("AppData/Roaming"), PathBuf::from)
            .join("Sajilo")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Sajilo")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map_or_else(|| home.join(".local/share"), PathBuf::from)
            .join("sajilo")
    }
}

/// The app was called Reel before; move its library to the new folder on first run.
fn migrate_old_data_dir(data_dir: &std::path::Path) {
    let Some(parent) = data_dir.parent() else {
        return;
    };
    let old = parent.join(if cfg!(target_os = "macos") {
        "Reel"
    } else {
        "reel"
    });
    if old.is_dir() && !data_dir.exists() {
        match std::fs::rename(&old, data_dir) {
            Ok(()) => {
                tracing::info!(from = %old.display(), to = %data_dir.display(), "moved library from Reel");
            }
            Err(e) => tracing::warn!(error = %e, "couldn't move the old Reel library"),
        }
    }
}

fn main() -> anyhow::Result<()> {
    ui::stats::mark_process_start();
    let args = Args::parse();
    if args.hold_lid {
        return lid_hold::hold_until_input_closes();
    }
    torrent::update::clean_up();
    // A second library remembers its own window, not this one's.
    let persistence_path = args.data_dir.as_ref().map(|dir| dir.join("app.ron"));
    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
    migrate_old_data_dir(&data_dir);
    logging::init(&data_dir);
    if args.self_test {
        return run_self_test();
    }
    // A second launch hands its links to the copy already open and exits.
    let inbox = match single_instance::claim(&data_dir, &single_instance::absolute_args(&args.add))
    {
        single_instance::Claim::Forwarded => {
            tracing::info!("Sajilo is already open; passed the arguments to it");
            return Ok(());
        }
        single_instance::Claim::Primary(inbox) => inbox,
    };
    let artwork_dir = data_dir.join("artwork");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting async runtime")?;
    let (commands, command_rx) = mpsc::channel(64);
    let (snapshot_tx, snapshot_rx) = watch::channel(std::sync::Arc::new(Snapshot::default()));
    url_scheme::register();
    let mailbox = inbox.mailbox();
    url_scheme::listen(&mailbox);
    for source in args.add {
        // `sajilo://` links go where later launches' do: the window opens them.
        if torrent::deeplink::parse(&source).is_some() {
            mailbox.send(vec![source]);
        } else {
            commands
                .try_send(Command::Add(source))
                .context("queueing startup link")?;
        }
    }

    // The player and the library load while the window opens.
    let (playback_tx, playback_rx) = std::sync::mpsc::channel();
    let core = std::thread::Builder::new()
        .name("start".into())
        .spawn({
            let runtime = runtime.handle().clone();
            let data_dir = data_dir.clone();
            let snapshots = (snapshot_tx, snapshot_rx.clone());
            move || start_core(&runtime, data_dir, command_rx, snapshots, &playback_tx)
        })
        .context("starting the core")?;

    let viewport = eframe::egui::ViewportBuilder::default();
    // Linux desktops match the window with its menu entry, and so its icon, by this.
    #[cfg(target_os = "linux")]
    let viewport = viewport.with_app_id("sajilo");
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("Sajilo")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(std::sync::Arc::new(app_icon::icon_data())),
        renderer: eframe::Renderer::Glow,
        persistence_path,
        ..Default::default()
    };
    let runtime_handle = runtime.handle().clone();
    eframe::run_native(
        "Sajilo",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            redraw_on_change(&runtime_handle, snapshot_rx.clone(), cc.egui_ctx.clone());
            artwork::install(&cc.egui_ctx, artwork_dir, runtime_handle);
            ui::icons::install(&cc.egui_ctx);
            ui::theme::apply(&cc.egui_ctx, false, false);
            inbox.attach(&cc.egui_ctx);
            // Again once the app has launched, in case AppKit replaced it.
            url_scheme::listen(&mailbox);
            let media = media_controls::MediaKeys::new(cc);
            menubar::install(&cc.egui_ctx);
            let playback = playback_rx.recv().ok().flatten();
            let video = playback.as_ref().and_then(|playback| {
                video::VideoSurface::new(cc, playback.mpv)
                    .inspect_err(|e| tracing::error!(error = format!("{e:#}"), "video surface"))
                    .ok()
            });
            Ok(Box::new(ui::SajiloApp::new(
                commands,
                snapshot_rx,
                playback.as_ref().map(|p| p.remote),
                playback.map(|p| p.state),
                video,
                Some(inbox),
                media,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("window failed: {e}"))?;

    // Closing the window drops the command sender, which ends the controller loop and
    // saves the library. Give it a moment to finish.
    if let Ok(controller) = core.join() {
        runtime.block_on(async {
            let _timed_out_is_fine = tokio::time::timeout(Duration::from_secs(5), controller).await;
        });
    }
    // An update was installed: start the new version now that the library is saved.
    // Give up the single-instance lock first, or the new version would hand
    // itself to this closing copy and quit.
    if let Some(installed) = updater::RELAUNCH.get() {
        single_instance::release(&data_dir);
        installed.relaunch()?;
    }
    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

/// What the window needs of the video player.
struct Playback {
    mpv: &'static libmpv2::Mpv,
    remote: &'static torrent::remote::Remote,
    state: watch::Receiver<torrent::player::PlayerState>,
}

/// Starts the video player, tells the window about it, and runs the controller.
fn start_core(
    runtime: &tokio::runtime::Handle,
    data_dir: PathBuf,
    commands: mpsc::Receiver<Command>,
    (snapshot_tx, snapshot_rx): (
        watch::Sender<std::sync::Arc<Snapshot>>,
        watch::Receiver<std::sync::Arc<Snapshot>>,
    ),
    window: &std::sync::mpsc::Sender<Option<Playback>>,
) -> tokio::task::JoinHandle<()> {
    let (player_tx, player_rx) = mpsc::channel(256);
    let player = Player::new(player_tx).map_err(|e| format!("{e:#}"));
    if let Err(e) = &player {
        tracing::error!(error = e, "video player unavailable");
    }
    let playback = player.as_ref().ok().and_then(|player| {
        let mpv = player.mpv();
        // One player for the whole run, so its remote can live as long.
        let remote = torrent::remote::Remote::new(mpv, player.subtitles().clone())
            .inspect_err(|e| tracing::error!(error = %e, "the player takes no orders"))
            .ok()?;
        sleep_guard::start(mpv, snapshot_rx);
        Some(Playback {
            mpv,
            remote: Box::leak(Box::new(remote)),
            state: player.state(),
        })
    });
    let _window_failed_to_open = window.send(playback);
    runtime.spawn(async move {
        if let Err(e) = Box::pin(controller::run(
            data_dir,
            commands,
            snapshot_tx.clone(),
            player,
            player_rx,
        ))
        .await
        {
            tracing::error!(error = format!("{e:#}"), "controller stopped");
            snapshot_tx.send_modify(|s| {
                let s = std::sync::Arc::make_mut(s);
                s.ready = true;
                s.last_error = Some(format!("Sajilo couldn't start: {e:#}"));
            });
        }
    })
}

/// Verifies artwork URI formatting, local file reading, image decoding, and log
/// secret redaction without opening a window (used in CI).
fn run_self_test() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("sajilo-self-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).context("creating self-test dir")?;
    let result = (|| -> anyhow::Result<()> {
        // 1x1 transparent PNG.
        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let img_path = dir.join("poster.png");
        std::fs::write(&img_path, PNG_1X1).context("writing self-test image")?;
        let uri = artwork::file_uri(&img_path);
        let stripped = uri
            .strip_prefix("file://")
            .context("file_uri missing file:// prefix")?;
        #[cfg(windows)]
        let fs_path = stripped.strip_prefix('/').unwrap_or(stripped);
        #[cfg(not(windows))]
        let fs_path = stripped;
        let bytes = std::fs::read(fs_path)
            .with_context(|| format!("reading artwork file URI {uri} ({fs_path})"))?;
        let decoded = image::load_from_memory(&bytes).context("decoding self-test PNG")?;
        anyhow::ensure!(
            decoded.width() == 1 && decoded.height() == 1,
            "unexpected self-test image size"
        );
        let redacted = logging::sanitize_secrets("api_key=secret_token_123");
        anyhow::ensure!(
            !redacted.contains("secret_token_123"),
            "secret not redacted"
        );
        println!("self-test: ok ({uri})");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Draws a frame when the app has something new to show, so the window needn't
/// keep looking.
fn redraw_on_change(
    runtime: &tokio::runtime::Handle,
    mut snapshot: watch::Receiver<std::sync::Arc<Snapshot>>,
    ctx: eframe::egui::Context,
) {
    runtime.spawn(async move {
        while snapshot.changed().await.is_ok() {
            ctx.request_repaint();
        }
    });
}
