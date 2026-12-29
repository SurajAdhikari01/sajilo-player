//! Sajilo: writes far into a file on a drive that can't leave gaps.
//!
//! exFAT and FAT have no sparse files: a write past what was written so far
//! first fills everything before it with zeros. A player asks for the end of a
//! video first, so the first pieces of a 2 GB episode waited 10 to 50 seconds
//! on a USB drive, and every other write and read of the file with them.
//!
//! Here such a write is kept in memory, where it can be read back at once, and
//! one thread fills the file in small steps, saving what is held as it gets
//! there. Until all of it is saved, [`unsaved`] keeps the record of finished
//! pieces from being written, so a crash can't leave a piece marked as here
//! whose bytes never reached the drive.

use std::{
    collections::BTreeMap,
    fs::File,
    io::IoSlice,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use parking_lot::{Mutex, RwLock};

use super::hiccup::patiently;
use super::opened_file::OurFileExt;

/// A gap this small is left to the drive to fill: some tens of milliseconds.
const NEAR: u64 = 8 << 20;
/// How much of a file is filled at a time; reads of it wait for one step.
const STEP: u64 = 16 << 20;
/// Most bytes held in memory for all files together.
const HELD_MAX: usize = 96 << 20;

/// Bytes held in memory now.
static HELD: AtomicUsize = AtomicUsize::new(0);
/// Files with something held that isn't on the drive yet.
static UNSAVED: AtomicUsize = AtomicUsize::new(0);
static FILLING: Mutex<Filling> = Mutex::new(Filling {
    files: Vec::new(),
    running: false,
});

struct Filling {
    files: Vec<Arc<LateWrites>>,
    running: bool,
}

/// Whether some finished piece is only in memory.
pub(crate) fn unsaved() -> bool {
    UNSAVED.load(Ordering::Acquire) > 0
}

#[derive(Default)]
struct Inner {
    /// Held bytes by where they go in the file.
    held: BTreeMap<u64, Arc<[u8]>>,
    /// Up to here a write needs no filling. Starts at 0, which is only slower.
    filled: u64,
    /// The file, while it is being filled.
    file: Option<Arc<File>>,
    /// Why filling stopped, e.g. a full drive.
    failed: Option<String>,
    cancelled: bool,
}

/// The late writes of one file.
#[derive(Default)]
pub(crate) struct LateWrites {
    /// Whether the drive fills gaps with zeros, once known.
    fills_gaps: Mutex<Option<bool>>,
    /// Whether anything is held, to leave other reads alone.
    active: AtomicBool,
    inner: Mutex<Inner>,
    /// Held for reading by writes that go straight to the file, and for writing
    /// by a filling step, which puts back a byte it read.
    direct: RwLock<()>,
}

impl std::fmt::Debug for LateWrites {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LateWrites").finish_non_exhaustive()
    }
}

impl LateWrites {
    #[cfg(test)]
    fn on_a_drive_that_fills_gaps() -> Arc<Self> {
        let late = Self::default();
        *late.fills_gaps.lock() = Some(true);
        Arc::new(late)
    }

    pub(crate) fn write(
        self: &Arc<Self>,
        file: &Arc<File>,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        let len = bufs[0].len() + bufs[1].len();
        if !*self
            .fills_gaps
            .lock()
            .get_or_insert_with(|| fills_gaps(file))
        {
            return file.pwrite_all_vectored(offset, bufs);
        }
        loop {
            let mut inner = self.inner.lock();
            if let Some(why) = &inner.failed {
                anyhow::bail!("writing to the file failed before: {why}");
            }
            if inner.file.is_none() && offset <= inner.filled + NEAR {
                let direct = self.direct.read();
                drop(inner);
                let written = file.pwrite_all_vectored(offset, bufs)?;
                drop(direct);
                let mut inner = self.inner.lock();
                inner.filled = inner.filled.max(offset + len as u64);
                return Ok(written);
            }
            if inner.cancelled {
                return Ok(len);
            }
            if HELD.load(Ordering::Relaxed) + len > HELD_MAX {
                // The thread is saving what is held: wait for room.
                drop(inner);
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            let bytes: Arc<[u8]> = [&*bufs[0], &*bufs[1]].concat().into();
            HELD.fetch_add(len, Ordering::Relaxed);
            if let Some(old) = inner.held.insert(offset, bytes) {
                HELD.fetch_sub(old.len(), Ordering::Relaxed);
            }
            self.active.store(true, Ordering::Release);
            let starts = inner.file.is_none();
            if starts {
                inner.file = Some(file.clone());
                UNSAVED.fetch_add(1, Ordering::AcqRel);
            }
            drop(inner);
            if starts {
                fill_in_background(self.clone());
            }
            return Ok(len);
        }
    }

    pub(crate) fn read(&self, file: &File, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        if !self.active.load(Ordering::Acquire) {
            return file.pread_exact(offset, buf);
        }
        let end = offset + buf.len() as u64;
        // What is held is copied first: it may be saved and let go meanwhile.
        let mut on_drive = Vec::new();
        {
            let inner = self.inner.lock();
            let from = inner
                .held
                .range(..=offset)
                .next_back()
                .map_or(offset, |(at, _)| *at);
            let mut at = offset;
            for (start, bytes) in inner.held.range(from..end) {
                let stop = start + bytes.len() as u64;
                if stop <= at {
                    continue;
                }
                let start_here = (*start).max(at);
                if start_here > at {
                    on_drive.push(at..start_here);
                }
                let stop_here = stop.min(end);
                buf[(start_here - offset) as usize..(stop_here - offset) as usize]
                    .copy_from_slice(
                        &bytes[(start_here - start) as usize..(stop_here - start) as usize],
                    );
                at = stop_here;
            }
            if at < end {
                on_drive.push(at..end);
            }
        }
        for gap in on_drive {
            file.pread_exact(
                gap.start,
                &mut buf[(gap.start - offset) as usize..(gap.end - offset) as usize],
            )?;
        }
        Ok(())
    }

    /// The file is being deleted: nothing held for it is needed.
    pub(crate) fn cancel(&self) {
        let mut inner = self.inner.lock();
        inner.cancelled = true;
        if inner.failed.is_some() && inner.file.is_some() {
            self.finish(&mut inner);
        }
    }

    fn finish(&self, inner: &mut Inner) {
        let left: usize = inner.held.values().map(|b| b.len()).sum();
        HELD.fetch_sub(left, Ordering::Relaxed);
        inner.held.clear();
        inner.file = None;
        self.active.store(false, Ordering::Release);
        UNSAVED.fetch_sub(1, Ordering::AcqRel);
    }

    /// Fills some of the file, or saves some of what is held. Whether that was
    /// the last of it.
    fn step(&self) -> bool {
        let (file, filled, block) = {
            let mut inner = self.inner.lock();
            if inner.cancelled || inner.held.is_empty() {
                self.finish(&mut inner);
                return true;
            }
            let Some(file) = inner.file.clone() else {
                return true;
            };
            let first = inner.held.iter().next().map(|(at, b)| (*at, b.clone()));
            (file, inner.filled, first)
        };
        let Some((offset, bytes)) = block else {
            return false;
        };
        let near = offset <= filled + STEP;
        let result = {
            let _alone = self.direct.write();
            patiently(|| {
                if near {
                    file.pwrite_all(offset, &bytes)
                } else {
                    touch(&file, filled + STEP)
                }
            })
        };
        let mut inner = self.inner.lock();
        if let Err(e) = result {
            tracing::warn!("filling a file up to its late pieces: {e:#}");
            inner.failed = Some(format!("{e:#}"));
            if inner.cancelled {
                self.finish(&mut inner);
            }
            // Else it stays unsaved: its pieces must not be recorded as here.
            return true;
        }
        if near {
            inner.filled = inner.filled.max(offset + bytes.len() as u64);
            // Unless the same place was written again meanwhile.
            if inner.held.get(&offset).is_some_and(|b| Arc::ptr_eq(b, &bytes)) {
                inner.held.remove(&offset);
                HELD.fetch_sub(bytes.len(), Ordering::Relaxed);
            }
        } else {
            inner.filled += STEP;
        }
        false
    }

    fn held_bytes(&self) -> usize {
        self.inner.lock().held.values().map(|b| b.len()).sum()
    }
}

impl Drop for LateWrites {
    /// The torrent stopped with some of it never saved. Its pieces are checked
    /// against the drive when it starts again, so nothing is claimed for them.
    fn drop(&mut self) {
        let inner = self.inner.get_mut();
        if inner.file.take().is_some() {
            let left: usize = inner.held.values().map(|b| b.len()).sum();
            HELD.fetch_sub(left, Ordering::Relaxed);
            UNSAVED.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// Makes the drive fill the file up to `at`, leaving what it holds as it is.
fn touch(file: &File, at: u64) -> anyhow::Result<()> {
    let mut byte = [0u8];
    if file.metadata()?.len() > at {
        file.pread_exact(at, &mut byte)?;
    }
    file.pwrite_all(at, &byte)
}

fn fill_in_background(late: Arc<LateWrites>) {
    let mut filling = FILLING.lock();
    filling.files.push(late);
    if filling.running {
        return;
    }
    filling.running = true;
    let started = std::thread::Builder::new()
        .name("late-writes".to_owned())
        .spawn(fill_all);
    if let Err(e) = started {
        tracing::warn!("no thread for late writes: {e:#}");
        filling.running = false;
    }
}

/// Until no file has anything held: a step of the one with the most.
fn fill_all() {
    loop {
        let next = {
            let mut filling = FILLING.lock();
            let next = filling.files.iter().max_by_key(|f| f.held_bytes()).cloned();
            if next.is_none() {
                filling.running = false;
            }
            next
        };
        let Some(late) = next else {
            return;
        };
        if late.step() {
            FILLING.lock().files.retain(|f| !Arc::ptr_eq(f, &late));
        }
    }
}

/// Whether the drive under `file` fills gaps with zeros.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn fills_gaps(file: &File) -> bool {
    nix::sys::statfs::fstatfs(file)
        .is_ok_and(|s| matches!(s.filesystem_type_name(), "exfat" | "msdos"))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn fills_gaps(file: &File) -> bool {
    const EXFAT: i64 = 0x2011_BAB0;
    const FAT: i64 = 0x4d44;
    #[allow(clippy::unnecessary_cast)]
    nix::sys::statfs::fstatfs(file).is_ok_and(|s| matches!(s.filesystem_type().0 as i64, EXFAT | FAT))
}

/// Windows: a drive that can't mark a file as sparse.
#[cfg(windows)]
fn fills_gaps(file: &File) -> bool {
    !super::sparse::mark_file_sparse(file)
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "android",
    windows
)))]
fn fills_gaps(_file: &File) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: u64 = 100 << 20;

    fn new_file(dir: &tempfile::TempDir) -> Arc<File> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.path().join("video"))
            .unwrap();
        file.set_len(LEN).unwrap();
        Arc::new(file)
    }

    fn write(late: &Arc<LateWrites>, file: &Arc<File>, at: u64, bytes: &[u8]) {
        let (a, b) = bytes.split_at(bytes.len() / 2);
        let bufs = [IoSlice::new(a), IoSlice::new(b)];
        assert_eq!(late.write(file, at, bufs).unwrap(), bytes.len());
    }

    fn wait_until_saved(late: &LateWrites) {
        for _ in 0..1000 {
            if !late.active.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("still held");
    }

    #[test]
    fn late_writes_read_back_at_once_and_reach_the_drive() {
        let dir = tempfile::TempDir::with_prefix("late").unwrap();
        let file = new_file(&dir);
        let late = LateWrites::on_a_drive_that_fills_gaps();
        // Data from an earlier run, where the filling steps put a byte back.
        let old = [7u8; 64];
        file.pwrite_all(STEP - 32, &old).unwrap();
        file.pwrite_all(3 * STEP - 32, &old).unwrap();

        let mut all = BTreeMap::new();
        for n in 0..200u64 {
            // From the end, the start and the middle, as a player asks.
            let at = match n % 3 {
                0 => LEN - (n + 1) * 16384,
                1 => n * 16384,
                _ => (50 << 20) + n * 16384,
            };
            let mut bytes = vec![0u8; 16384];
            rand::fill(&mut bytes[..]);
            write(&late, &file, at, &bytes);
            let mut back = vec![0u8; 16384];
            late.read(&file, at, &mut back).unwrap();
            assert!(back == bytes, "read back {n}");
            all.insert(at, bytes);
        }
        wait_until_saved(&late);
        for (at, bytes) in &all {
            let mut back = vec![0u8; bytes.len()];
            file.pread_exact(*at, &mut back).unwrap();
            assert!(back == *bytes, "on the drive at {at}");
        }
        let mut back = [0u8; 64];
        file.pread_exact(3 * STEP - 32, &mut back).unwrap();
        assert_eq!(back, old);
    }

    #[test]
    fn a_read_takes_part_from_memory_and_part_from_the_drive() {
        let dir = tempfile::TempDir::with_prefix("late").unwrap();
        let file = new_file(&dir);
        let late = LateWrites::on_a_drive_that_fills_gaps();
        file.pwrite_all(1000, &[1u8; 100]).unwrap();
        {
            // Held by hand: no thread saves it while the test looks.
            let mut inner = late.inner.lock();
            inner.held.insert(1020, vec![2u8; 10].into());
            inner.held.insert(1050, vec![3u8; 10].into());
        }
        late.active.store(true, Ordering::Release);
        let mut back = [0u8; 100];
        late.read(&file, 1000, &mut back).unwrap();
        let mut want = [1u8; 100];
        want[20..30].fill(2);
        want[50..60].fill(3);
        assert_eq!(back, want);
        let mut inside = [0u8; 4];
        late.read(&file, 1053, &mut inside).unwrap();
        assert_eq!(inside, [3; 4]);
    }

    #[test]
    fn a_deleted_file_lets_go_of_what_was_held() {
        let dir = tempfile::TempDir::with_prefix("late").unwrap();
        let file = new_file(&dir);
        let late = LateWrites::on_a_drive_that_fills_gaps();
        write(&late, &file, LEN - 16384, &[9u8; 16384]);
        late.cancel();
        wait_until_saved(&late);
        assert_eq!(late.held_bytes(), 0);
    }
}
