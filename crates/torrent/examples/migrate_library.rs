//! Dry run of the library migration: reads a `library.json`, prints what migrating
//! it would do and writes the result next to it as `library.v2.preview.json`. The
//! input file is never changed.
//!
//! `cargo run -p torrent --example migrate_library -- /path/to/copy/library.json`

use std::path::PathBuf;

use anyhow::Context as _;
use torrent::library::{Library, torrent_files};

fn main() -> anyhow::Result<()> {
    let path: PathBuf = std::env::args_os()
        .nth(1)
        .context("usage: migrate_library <library.json>")?
        .into();
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let (library, report) = Library::parse(&bytes, torrent_files::from_source)?;
    let Some(report) = report else {
        println!(
            "{} is already version {}; nothing to migrate.",
            path.display(),
            library.version
        );
        return Ok(());
    };
    print!("{report}");
    for title in &library.titles {
        println!(
            "\ntitle {} ({}) “{}”, IMDb {}, {} progress entr{}:",
            title.id,
            title.kind.stremio(),
            title.name,
            title.imdb_id.as_deref().unwrap_or("not known yet"),
            title.progress.len(),
            if title.progress.len() == 1 {
                "y"
            } else {
                "ies"
            },
        );
        for (key, progress) in &title.progress {
            println!(
                "  {key}: watched {}, at {:.0}s of {:.0}s, last watched {}",
                progress.watched,
                progress.position_secs,
                progress.duration_secs,
                progress.last_watched_at
            );
        }
    }
    for download in &library.downloads {
        println!("\ndownload {} → {}", download.name, download.title_id);
        for (file, key) in &download.episodes {
            let kept = download.files.as_ref().is_none_or(|f| f.contains(file));
            println!(
                "  file {file:>3} → {key}{}",
                if kept { "" } else { "   (not chosen)" }
            );
        }
    }
    let preview = path.with_file_name("library.v2.preview.json");
    std::fs::write(&preview, serde_json::to_vec_pretty(&library)?)?;
    println!("\nwrote {}", preview.display());
    Ok(())
}
