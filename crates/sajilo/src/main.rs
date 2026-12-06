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
mod media_controls;
mod preview;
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
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Folder for the library and saved `.torrent` files.
    #[arg(long, env = "SAJILO_DATA_DIR")]
    data_dir: Option<PathBuf>,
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
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,librqbit=warn")),
        )
        .init();
    let args = Args::parse();
    torrent::update::clean_up();
    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
    migrate_old_data_dir(&data_dir);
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
    let (snapshot_tx, snapshot_rx) = watch::channel(Snapshot::default());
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

    let (player_tx, player_rx) = mpsc::channel(256);
    let player = Player::new(player_tx).map_err(|e| format!("{e:#}"));
    if let Err(e) = &player {
        tracing::error!(error = e, "video player unavailable");
    }
    let mpv = player.as_ref().ok().map(Player::mpv);
    if let Some(mpv) = mpv {
        sleep_guard::start(mpv);
    }

    let controller = runtime.spawn({
        let snapshot_tx = snapshot_tx;
        async move {
            if let Err(e) = Box::pin(controller::run(
                data_dir,
                command_rx,
                snapshot_tx.clone(),
                player,
                player_rx,
            ))
            .await
            {
                tracing::error!(error = format!("{e:#}"), "controller stopped");
                snapshot_tx.send_modify(|s| {
                    s.ready = true;
                    s.last_error = Some(format!("Sajilo couldn't start: {e:#}"));
                });
            }
        }
    });

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Sajilo")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 560.0])
            .with_icon(std::sync::Arc::new(app_icon::icon_data())),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Sajilo",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            artwork::install(&cc.egui_ctx, artwork_dir);
            ui::icons::install(&cc.egui_ctx);
            ui::theme::apply(&cc.egui_ctx, false);
            inbox.attach(&cc.egui_ctx);
            // Again once the app has launched, in case AppKit replaced it.
            url_scheme::listen(&mailbox);
            let media = media_controls::MediaKeys::new(cc);
            let video = mpv.and_then(|mpv| {
                video::VideoSurface::new(cc, mpv)
                    .inspect_err(|e| tracing::error!(error = format!("{e:#}"), "video surface"))
                    .ok()
            });
            let preview = preview::Preview::new(cc)
                .inspect_err(|e| tracing::warn!(error = format!("{e:#}"), "hover previews off"))
                .ok();
            Ok(Box::new(ui::SajiloApp::new(
                commands,
                snapshot_rx,
                mpv,
                video,
                preview,
                Some(inbox),
                media,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("window failed: {e}"))?;

    // Closing the window drops the command sender, which ends the controller loop and
    // saves the library. Give it a moment to finish.
    runtime.block_on(async {
        let _timed_out_is_fine = tokio::time::timeout(Duration::from_secs(5), controller).await;
    });
    // An update was installed: start the new version now that the library is saved.
    if let Some(installed) = updater::RELAUNCH.get() {
        installed.relaunch()?;
    }
    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}
