//! Artwork kept on disk. Posters, backdrops and stills are downloaded once into
//! the data folder, on a bounded Tokio semaphore, and loaded from there on every
//! later start instead of being fetched again each time the app opens.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use tokio::sync::Semaphore;

/// Downloads at once.
const WORKERS: usize = 4;

/// The longest side an image is kept at. A 5000-pixel original costs over
/// 60 MB; at this size a backdrop costs about 4 MB and still fills the window.
const MAX_SIDE: u32 = 1280;

/// Ends the address of an image only ever drawn small, such as a channel's
/// logo: it is kept at [`SMALL_SIDE`]. A page of logos kept at full size cost
/// hundreds of megabytes.
pub const SMALL: &str = "#small";
const SMALL_SIDE: u32 = 160;

/// The longest side a poster is kept at: 512 by 768, sharp on the largest card.
/// An add-on's 853 by 1280 one took six times the memory of TMDB's.
const POSTER_SIDE: u32 = 768;

/// The longest side to keep the image at `url` at.
fn side_for(url: &str) -> u32 {
    if url.ends_with(SMALL) {
        SMALL_SIDE
    } else {
        MAX_SIDE
    }
}

/// Memory loaded images may hold (textures, and the files and pixels of those
/// still loading) before the longest unused are dropped; they load again
/// from disk when drawn. About 230 posters.
pub const LOADED_BUDGET: usize = 160 * 1024 * 1024;

/// Bytes egui holds for the images it has loaded: their files, decoded pixels
/// and textures.
#[must_use]
pub fn loaded_bytes(ctx: &egui::Context) -> usize {
    let loaders = ctx.loaders();
    let files: usize = loaders.bytes.lock().iter().map(|l| l.byte_size()).sum();
    let pixels: usize = loaders.image.lock().iter().map(|l| l.byte_size()).sum();
    let textures: usize = loaders.texture.lock().iter().map(|l| l.byte_size()).sum();
    files + pixels + textures
}

/// Drops the half of the loaded images that went longest without being drawn,
/// leaving the ones on screen. False when there was nothing to drop.
pub fn drop_unused(ctx: &egui::Context) -> bool {
    let Some(cache) = CACHE.get() else {
        return false;
    };
    let Ok(mut ready) = cache.ready.lock() else {
        return false;
    };
    let old = longest_unused(&ready, Instant::now());
    for url in &old {
        ready.remove(url);
    }
    drop(ready);
    if let Ok(mut seen) = cache.seen.lock() {
        // So that they are looked for on disk again when next drawn.
        for url in &old {
            seen.remove(url);
        }
    }
    for url in &old {
        ctx.forget_image(&file_uri(&path_for(&cache.dir, url)));
    }
    !old.is_empty()
}

/// The older half of the images not drawn in the last few seconds.
fn longest_unused(drawn: &HashMap<String, Instant>, now: Instant) -> Vec<String> {
    let mut old: Vec<(&String, Instant)> = drawn
        .iter()
        .map(|(url, at)| (url, *at))
        .filter(|(_, at)| now.duration_since(*at) > ON_SCREEN)
        .collect();
    old.sort_by_key(|(_, at)| *at);
    old.truncate(old.len().div_ceil(2));
    old.into_iter().map(|(url, _)| url.clone()).collect()
}

/// An image drawn this recently is still in view. The window may draw
/// nothing for a while when nothing moves, so this is generous.
const ON_SCREEN: Duration = Duration::from_secs(10);

/// Marks a cache folder whose older, full-size images were already shrunk.
const SHRUNK_MARKER: &str = ".shrunk-768";

struct Cache {
    dir: PathBuf,
    ctx: egui::Context,
    runtime: tokio::runtime::Handle,
    client: reqwest::Client,
    permits: Arc<Semaphore>,
    /// Images on disk, by URL, with when each was last drawn.
    ready: Mutex<HashMap<String, Instant>>,
    /// Images already looked for on disk or queued to download, by URL.
    seen: Mutex<HashSet<String>>,
    /// Images that failed to cache on disk; fall back to loading the remote URL directly.
    failed: Mutex<HashSet<String>>,
    /// The main colour of images looked at so far, by the hash of their URL.
    tones: Mutex<HashMap<u64, [u8; 3]>>,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

/// Formats a local filesystem path as a `file://` URI that `egui_extras`'s
/// file loader can read on both Unix (`file:///...`), Windows drive paths
/// (`file:///C:/...`), and Windows UNC paths (`file://server/share/...`).
#[must_use]
pub fn file_uri(path: &Path) -> String {
    file_uri_from_str(&path.to_string_lossy())
}

fn file_uri_from_str(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    if normalized.starts_with("//") {
        // UNC path (`\\server\share\...` -> `//server/share/...` -> `file://server/share/...`).
        format!("file:{normalized}")
    } else if normalized.starts_with('/') {
        // Unix absolute path (`/Users/...` -> `file:///Users/...`).
        format!("file://{normalized}")
    } else {
        // Windows drive path (`C:/Users/...` -> `file:///C:/Users/...`).
        // `egui_extras::FileLoader` strips `file://` then requires a leading `/` before
        // drive letters; otherwise it treats the path as a `\\host\share` UNC path.
        format!("file:///{normalized}")
    }
}

/// Starts the cache in `dir`. Without it, images load straight from the web.
pub fn install(ctx: &egui::Context, dir: PathBuf, runtime: tokio::runtime::Handle) {
    // Once an image is a texture its file and pixels are never read again, but
    // egui keeps them unless told not to. On an 8 GB Mac they were swapped out,
    // and the app froze while they came back.
    ctx.options_mut(|o| o.reduce_texture_memory = true);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(error = %e, dir = %dir.display(), "artwork cache off");
        return;
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("Sajilo/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(error = %e, "artwork HTTP client unavailable; caching off");
            return;
        }
    };
    let tones = read_tones(&dir);
    let sweep_dir = dir.clone();
    runtime.spawn_blocking(move || {
        drop_unreadable(&sweep_dir);
        shrink_cached(&sweep_dir);
    });
    let _already_installed_is_fine = CACHE.set(Cache {
        dir,
        ctx: ctx.clone(),
        runtime,
        client,
        permits: Arc::new(Semaphore::new(WORKERS)),
        ready: Mutex::default(),
        seen: Mutex::default(),
        failed: Mutex::default(),
        tones: Mutex::new(tones),
    });
}

/// Where to load the image at `url` from: its copy on disk once there is one.
/// Until then `None`, while it downloads in the background. If caching fails,
/// falls back to returning `url` so `egui_extras` can load it directly.
pub fn uri(url: &str) -> Option<String> {
    let Some(cache) = CACHE.get() else {
        return Some(url.to_owned());
    };
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Some(url.to_owned());
    }
    let path = path_for(&cache.dir, url);
    if let Ok(mut ready) = cache.ready.lock()
        && let Some(drawn) = ready.get_mut(url)
    {
        *drawn = Instant::now();
        drop(ready);
        return Some(file_uri(&path));
    }
    if cache.failed.lock().is_ok_and(|f| f.contains(url)) {
        return Some(url.to_owned());
    }
    let first_time = cache
        .seen
        .lock()
        .is_ok_and(|mut s| s.insert(url.to_owned()));
    if !first_time {
        return None;
    }
    if path.is_file() {
        if let Ok(mut ready) = cache.ready.lock() {
            ready.insert(url.to_owned(), Instant::now());
        }
        let uri = file_uri(&path);
        if !url.ends_with(SMALL) && tone(url).is_none() {
            // Kept before colours were: look at it once, one at a time.
            let url = url.to_owned();
            cache.runtime.spawn(async move {
                let Ok(_permit) = cache.permits.acquire().await else {
                    return;
                };
                let _nothing_to_do_if_it_fails =
                    tokio::task::spawn_blocking(move || keep_tone(&url, &path)).await;
            });
        }
        return Some(uri);
    }
    let url_owned = url.to_owned();
    cache.runtime.spawn(async move {
        download_and_store(url_owned, path).await;
    });
    None
}

/// The main colour of the artwork at `url`, once it was on disk.
#[must_use]
pub fn tone(url: &str) -> Option<[u8; 3]> {
    CACHE.get()?.tones.lock().ok()?.get(&fnv1a(url)).copied()
}

/// Works out the main colour of the image at `path` and remembers it for every
/// later start, so a placeholder has the poster's colour before the poster.
fn keep_tone(url: &str, path: &Path) {
    use std::io::Write as _;
    let Some(cache) = CACHE.get() else {
        return;
    };
    let Some(tone) = image::ImageReader::open(path)
        .and_then(image::ImageReader::with_guessed_format)
        .ok()
        .and_then(|reader| reader.decode().ok())
        .and_then(|image| main_tone(&image.thumbnail(32, 32).to_rgb8()))
    else {
        return;
    };
    let hash = fnv1a(url);
    if let Ok(mut tones) = cache.tones.lock() {
        tones.insert(hash, tone);
    }
    let [r, g, b] = tone;
    let _worked_out_again_next_start = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(cache.dir.join(TONES))
        .and_then(|mut file| writeln!(file, "{hash:016x} {r:02x}{g:02x}{b:02x}"));
}

/// Where the colours are kept: a hash and `rrggbb` a line.
const TONES: &str = "tones.txt";

fn read_tones(dir: &Path) -> HashMap<u64, [u8; 3]> {
    std::fs::read_to_string(dir.join(TONES))
        .unwrap_or_default()
        .lines()
        .filter_map(parse_tone)
        .collect()
}

fn parse_tone(line: &str) -> Option<(u64, [u8; 3])> {
    let (hash, color) = line.split_once(' ')?;
    let part = |at: usize| u8::from_str_radix(color.get(at..at + 2)?, 16).ok();
    Some((
        u64::from_str_radix(hash, 16).ok()?,
        [part(0)?, part(2)?, part(4)?],
    ))
}

/// The colour that stands out in `image`: the average of its strongest hue, or
/// of everything when it is nearly grey.
fn main_tone(image: &image::RgbImage) -> Option<[u8; 3]> {
    const HUES: usize = 12;
    let mut sums = [[0_u64; 4]; HUES];
    let mut all = [0_u64; 4];
    for pixel in image.pixels() {
        let [r, g, b] = pixel.0.map(u64::from);
        let most = r.max(g).max(b);
        let spread = most - r.min(g).min(b);
        for (sum, part) in all.iter_mut().zip([r, g, b, 1]) {
            *sum += part;
        }
        // Greys and near-blacks have no hue to speak of.
        if spread < 32 {
            continue;
        }
        // Sixths of the colour wheel, in halves.
        let (base, up, down) = if most == r {
            (0, g, b)
        } else if most == g {
            (4, b, r)
        } else {
            (8, r, g)
        };
        let half = u64::from(up.abs_diff(down) * 2 >= spread);
        let place = if up >= down {
            base + half
        } else {
            base + 11 - half
        };
        let Some(sum) = usize::try_from(place)
            .ok()
            .and_then(|p| sums.get_mut(p % HUES))
        else {
            continue;
        };
        // Vivid pixels count for more than many dull ones.
        for (sum, part) in sum.iter_mut().zip([r, g, b, 1]) {
            *sum += part * spread;
        }
    }
    let strongest = sums.into_iter().max_by_key(|s| s[3])?;
    let [r, g, b, weight] = if strongest[3] > 0 { strongest } else { all };
    let part = |sum: u64| u8::try_from(sum.checked_div(weight)?).ok();
    Some([part(r)?, part(g)?, part(b)?])
}

async fn download_and_store(url: String, path: PathBuf) {
    let Some(cache) = CACHE.get() else {
        return;
    };
    let Ok(_permit) = cache.permits.acquire().await else {
        return;
    };
    match download(&cache.client, &url, &path).await {
        Ok(()) => {
            if let Ok(mut ready) = cache.ready.lock() {
                ready.insert(url, Instant::now());
            }
        }
        Err(e) => {
            tracing::warn!(%url, error = %e, "downloading artwork");
            if let Ok(mut seen) = cache.seen.lock() {
                seen.remove(&url);
            }
            if let Ok(mut failed) = cache.failed.lock() {
                failed.insert(url);
            }
        }
    }
    cache.ctx.request_repaint();
}

async fn download(client: &reqwest::Client, url: &str, path: &Path) -> anyhow::Result<()> {
    let response = client.get(url).send().await?;
    let status = response.status();
    anyhow::ensure!(status.is_success(), "HTTP {status}");
    let bytes = response.bytes().await?;
    anyhow::ensure!(!bytes.is_empty(), "empty image");
    let path = path.to_path_buf();
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        let smaller = shrink(&bytes, side_for(&url));
        write_atomic(&path, smaller.as_deref().unwrap_or(&bytes))?;
        if !url.ends_with(SMALL) {
            keep_tone(&url, &path);
        }
        std::io::Result::Ok(())
    })
    .await??;
    Ok(())
}

/// The size to scale a `width` by `height` image to, or `None` when it already
/// fits within `side`.
fn fitted(width: u32, height: u32, side: u32) -> Option<(u32, u32)> {
    let longest = width.max(height);
    // Taller than wide is a poster; nothing tall is ever drawn large.
    let side = if height > width {
        side.min(POSTER_SIDE)
    } else {
        side
    };
    if longest <= side {
        return None;
    }
    let scale = |length: u32| {
        u32::try_from(u64::from(length) * u64::from(side) / u64::from(longest))
            .unwrap_or(side)
            .max(1)
    };
    Some((scale(width), scale(height)))
}

/// `bytes` re-encoded at most `side` pixels on the longest side, in the same
/// format; `None` when the image is already small enough or can't be read.
fn shrink(bytes: &[u8], side: u32) -> Option<Vec<u8>> {
    let format = image::guess_format(bytes).ok()?;
    let image = image::load_from_memory_with_format(bytes, format).ok()?;
    let (width, height) = fitted(image.width(), image.height(), side)?;
    let mut small = image.resize(width, height, image::imageops::FilterType::Triangle);
    if format == image::ImageFormat::Jpeg {
        small = image::DynamicImage::ImageRgb8(small.to_rgb8());
    }
    let mut out = std::io::Cursor::new(Vec::new());
    small.write_to(&mut out, format).ok()?;
    Some(out.into_inner())
}

/// Deletes files earlier versions named `.img`: egui refuses that extension,
/// so they never showed. They download again under a name it reads.
fn drop_unreadable(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "img") {
            let _gone_already_is_fine = std::fs::remove_file(&path);
        }
    }
}

/// Shrinks the images cached before [`MAX_SIDE`] applied, once per folder.
fn shrink_cached(dir: &Path) {
    let marker = dir.join(SHRUNK_MARKER);
    if marker.exists() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut shrunk = 0_usize;
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        // Some files carry no format in their name, so read it from the bytes.
        let too_big = image::ImageReader::open(&path)
            .and_then(image::ImageReader::with_guessed_format)
            .ok()
            .and_then(|reader| reader.into_dimensions().ok())
            .is_some_and(|(width, height)| fitted(width, height, MAX_SIDE).is_some());
        if !too_big {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if let Some(smaller) = shrink(&bytes, MAX_SIDE)
            && write_atomic(&path, &smaller).is_ok()
        {
            shrunk += 1;
        }
    }
    tracing::info!(shrunk, "shrank cached artwork");
    let _retried_next_start_if_this_fails = std::fs::write(&marker, b"");
}

/// Writes `bytes` to a `.part` file beside `path` and renames it into place,
/// removing any pre-existing target so `rename` succeeds on Windows.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let partial = path.with_extension("part");
    std::fs::write(&partial, bytes)?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    match std::fs::rename(&partial, path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(path)?;
            std::fs::rename(&partial, path)
        }
        Err(err) => Err(err),
    }
}

/// The cache file for `url`: a hash of it, keeping the image's extension.
/// The cache file for `url`, named after its hash with the image's extension
/// read from the URL's path (`?utm_source=en.wikipedia.org` is not one). With
/// none known the file has no extension: egui then reads the format from the
/// bytes, where an unknown one (`.img`) made it refuse the file.
fn path_for(dir: &Path, url: &str) -> PathBuf {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png" | "webp"));
    let hash = fnv1a(url);
    dir.join(ext.map_or_else(
        || format!("{hash:016x}"),
        |ext| format!("{hash:016x}.{ext}"),
    ))
}

/// FNV-1a: a stable hash, so the same URL maps to the same file across versions.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test setup and file I/O assertions")]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn large_images_shrink_to_the_longest_side_limit() {
        assert_eq!(fitted(1280, 720, MAX_SIDE), None);
        assert_eq!(fitted(500, 750, MAX_SIDE), None);
        assert_eq!(fitted(5582, 3140, MAX_SIDE), Some((1280, 720)));
        assert_eq!(fitted(2000, 3000, MAX_SIDE), Some((512, 768)));
        assert_eq!(fitted(100_000, 10, MAX_SIDE), Some((1280, 1)));

        let big = image::DynamicImage::new_rgb8(2560, 1440);
        let mut png = std::io::Cursor::new(Vec::new());
        big.write_to(&mut png, image::ImageFormat::Png)
            .expect("encode test image");
        let small = shrink(png.get_ref(), side_for("https://x.test/a.png")).expect("shrinks");
        assert_eq!(
            image::guess_format(&small).expect("format"),
            image::ImageFormat::Png
        );
        let small = image::load_from_memory(&small).expect("decode");
        assert_eq!((small.width(), small.height()), (1280, 720));
        let mut fits = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(640, 360)
            .write_to(&mut fits, image::ImageFormat::Png)
            .expect("encode test image");
        assert!(shrink(fits.get_ref(), MAX_SIDE).is_none());
        let logo = shrink(fits.get_ref(), side_for("https://x.test/a.png#small"));
        assert!(logo.is_some(), "a channel's logo is kept small");
    }

    #[test]
    fn finds_the_colour_that_stands_out() {
        // Mostly dark grey, with a red corner.
        let poster = image::RgbImage::from_fn(20, 20, |x, y| {
            if x < 6 && y < 6 {
                image::Rgb([200, 30, 40])
            } else {
                image::Rgb([30, 32, 35])
            }
        });
        assert_eq!(main_tone(&poster), Some([200, 30, 40]));
        let grey = image::RgbImage::from_pixel(4, 4, image::Rgb([90, 90, 90]));
        assert_eq!(main_tone(&grey), Some([90, 90, 90]));
        assert_eq!(main_tone(&image::RgbImage::new(0, 0)), None);
        assert_eq!(parse_tone("00ff c81e28"), Some((255, [200, 30, 40])));
        assert_eq!(parse_tone("00ff c81"), None, "cut off while it was written");
    }

    #[test]
    fn drops_the_images_unused_for_longest() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let drawn: HashMap<String, Instant> = [("a", 0), ("b", 30), ("c", 5), ("shown", 99)]
            .map(|(url, secs)| (url.to_owned(), at(secs)))
            .into();
        assert_eq!(longest_unused(&drawn, at(100)), ["a", "c"]);
        assert_eq!(longest_unused(&drawn, at(5)), Vec::<String>::new());
    }

    #[test]
    fn cache_files_are_stable_and_keep_the_extension() {
        let dir = Path::new("/cache");
        let poster = "https://image.tmdb.org/t/p/w342/abc.jpg";
        assert_eq!(path_for(dir, poster), path_for(dir, poster));
        assert_eq!(
            path_for(dir, poster).extension().and_then(|e| e.to_str()),
            Some("jpg")
        );
        assert_ne!(
            path_for(dir, poster),
            path_for(dir, "https://image.tmdb.org/t/p/w342/abd.jpg")
        );
        assert_eq!(
            path_for(dir, "https://example.com/poster?size=big").extension(),
            None
        );
        // Wikipedia's poster links end in a query with dots in it.
        let wiki = "https://upload.wikimedia.org/wikipedia/commons/8/8f/Sintel_poster.jpg\
                    ?utm_source=en.wikipedia.org&utm_campaign=api";
        assert_eq!(
            path_for(dir, wiki).extension().and_then(|e| e.to_str()),
            Some("jpg")
        );
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn file_uri_handles_unix_and_windows_paths() {
        assert_eq!(
            file_uri_from_str("/Users/alice/Library/Application Support/Sajilo/artwork/abc.webp"),
            "file:///Users/alice/Library/Application Support/Sajilo/artwork/abc.webp"
        );
        // Must have three slashes before a Windows drive letter (`file:///C:/...`),
        // because egui_extras strips `file://` and treats paths without a leading `/`
        // as `\\host\share` UNC network paths.
        assert_eq!(
            file_uri_from_str(r"C:\Users\alice\AppData\Roaming\Sajilo\artwork\abc.webp"),
            "file:///C:/Users/alice/AppData/Roaming/Sajilo/artwork/abc.webp"
        );
        assert_eq!(
            file_uri_from_str(r"\\nas\media\poster.jpg"),
            "file://nas/media/poster.jpg"
        );
    }

    #[test]
    fn write_atomic_overwrites_existing_target() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("sajilo-artwork-test-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let target = dir.join("poster.webp");

        write_atomic(&target, b"first").expect("write first");
        write_atomic(&target, b"second").expect("overwrite second");
        assert_eq!(std::fs::read(&target).expect("read target"), b"second");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
