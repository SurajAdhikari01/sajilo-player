//! Sajilo: a drive that stops answering for a moment.
//!
//! A USB drive now and then fails a read or a write with an I/O error and works
//! again a second later. One such error used to stop the whole torrent, and with
//! it the video playing from it. Here it is tried again for a few seconds first.

use std::time::Duration;

/// How long to wait before each new try: some six seconds in all.
const WAITS_MS: [u64; 6] = [100, 200, 400, 800, 1600, 3200];

/// Does `io`, again for a while when the drive itself failed. Any other error,
/// like a full drive, is given at once.
pub(super) fn patiently<T>(io: impl FnMut() -> anyhow::Result<T>) -> anyhow::Result<T> {
    try_again(io, |ms| std::thread::sleep(Duration::from_millis(ms)))
}

fn try_again<T>(
    mut io: impl FnMut() -> anyhow::Result<T>,
    wait: impl Fn(u64),
) -> anyhow::Result<T> {
    for ms in WAITS_MS {
        match io() {
            Err(e) if is_hiccup(&e) => {
                tracing::warn!("the drive didn't answer, trying again: {e:#}");
                wait(ms);
            }
            result => return result,
        }
    }
    io()
}

fn is_hiccup(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        #[cfg(unix)]
        if cause.downcast_ref::<nix::errno::Errno>() == Some(&nix::errno::Errno::EIO) {
            return true;
        }
        cause
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::raw_os_error)
            .is_some_and(|code| CODES.contains(&code))
    })
}

/// EIO.
#[cfg(unix)]
const CODES: [i32; 1] = [5];
/// `ERROR_NOT_READY`, `ERROR_CRC`, `ERROR_SEM_TIMEOUT`, `ERROR_IO_DEVICE`.
#[cfg(not(unix))]
const CODES: [i32; 4] = [21, 23, 121, 1117];

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context as _;
    use std::cell::Cell;

    fn failing(times: usize, code: i32) -> (Cell<usize>, impl Fn(&Cell<usize>) -> anyhow::Result<u8>) {
        (Cell::new(0), move |tried: &Cell<usize>| {
            tried.set(tried.get() + 1);
            if tried.get() > times {
                return Ok(1);
            }
            Err(std::io::Error::from_raw_os_error(code)).context("writing")
        })
    }

    #[test]
    fn a_drive_that_comes_back_is_no_error() {
        let (tried, io) = failing(3, CODES[0]);
        assert_eq!(try_again(|| io(&tried), |_| ()).unwrap(), 1);
        assert_eq!(tried.get(), 4);
    }

    #[test]
    fn a_drive_that_stays_away_is_an_error() {
        let (tried, io) = failing(100, CODES[0]);
        assert!(try_again(|| io(&tried), |_| ()).is_err());
        assert_eq!(tried.get(), WAITS_MS.len() + 1);
    }

    #[test]
    fn a_full_drive_is_told_at_once() {
        // ENOSPC, or ERROR_DISK_FULL.
        let (tried, io) = failing(100, if cfg!(unix) { 28 } else { 112 });
        assert!(try_again(|| io(&tried), |_| ()).is_err());
        assert_eq!(tried.get(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn an_error_from_the_vectored_write_counts_too() {
        let e = anyhow::Error::new(nix::errno::Errno::EIO).context("error calling pwritev");
        assert!(is_hiccup(&e));
    }
}
