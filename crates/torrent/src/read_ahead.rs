//! Reading a video ahead of the device that plays it.
//!
//! A TV holds only a few seconds of video itself. Read one small piece at a
//! time, every pause of a busy drive reached it and showed as loading, even
//! with the whole file on disk. So a task of its own reads large blocks and
//! keeps some ready.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use tokio::io::{AsyncRead, AsyncReadExt as _, ReadBuf};
use tokio::sync::mpsc;

/// One read. Drives give far more a second in reads this size than in small ones.
const BLOCK: usize = 1024 * 1024;
/// Blocks kept ready for a video that is all here: a minute of a usual 1080p film.
pub const COMPLETE: usize = 24;
/// The same for one still downloading: reading far ahead would pull the
/// download away from what plays now.
pub const DOWNLOADING: usize = 3;
/// A read slower than this is worth a line in the log.
const SLOW: Duration = Duration::from_secs(1);

/// A reader served from blocks read ahead by a task, which ends with it.
#[derive(Debug)]
pub struct ReadAhead {
    blocks: mpsc::Receiver<std::io::Result<Bytes>>,
    now: Bytes,
}

impl ReadAhead {
    /// Reads `source` to its end, up to `ready` blocks ahead.
    pub fn new(source: impl AsyncRead + Send + Unpin + 'static, ready: usize) -> Self {
        let (tx, blocks) = mpsc::channel(ready.max(1));
        tokio::spawn(fill(source, tx));
        Self {
            blocks,
            now: Bytes::new(),
        }
    }
}

async fn fill(mut source: impl AsyncRead + Send + Unpin, tx: mpsc::Sender<std::io::Result<Bytes>>) {
    loop {
        let mut block = Vec::with_capacity(BLOCK);
        let from = Instant::now();
        let read = tokio::select! {
            read = source.read_buf(&mut block) => read,
            // The device left.
            () = tx.closed() => return,
        };
        let took = from.elapsed();
        if took >= SLOW {
            let ready = tx.max_capacity() - tx.capacity();
            tracing::info!(
                ms = took.as_millis(),
                ready,
                "slow read of a video for a device"
            );
        }
        let ended = !matches!(read, Ok(n) if n > 0);
        let message = match read {
            Ok(0) => return,
            Ok(_) => Ok(Bytes::from(block)),
            Err(e) => {
                tracing::warn!(error = %e, "reading a video for a device");
                Err(e)
            }
        };
        if tx.send(message).await.is_err() || ended {
            return;
        }
    }
}

impl AsyncRead for ReadAhead {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        while self.now.is_empty() {
            match self.blocks.poll_recv(cx) {
                Poll::Ready(Some(Ok(block))) => self.now = block,
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(e)),
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
        let part = self.now.len().min(buf.remaining());
        buf.put_slice(&self.now.split_to(part));
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drive that stops for a while after its first `quick` bytes.
    struct Hiccup {
        left: usize,
        quick: usize,
        pause: Pin<Box<tokio::time::Sleep>>,
    }

    impl AsyncRead for Hiccup {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            if self.quick == 0 && self.pause.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            let n = self.left.min(buf.remaining()).min(BLOCK);
            buf.put_slice(&vec![7; n]);
            self.left -= n;
            self.quick = self.quick.saturating_sub(n);
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_of_the_drive_does_not_reach_the_device() -> std::io::Result<()> {
        let source = Hiccup {
            left: 8 * BLOCK,
            quick: 6 * BLOCK,
            pause: Box::pin(tokio::time::sleep(Duration::from_secs(5))),
        };
        let mut ahead = ReadAhead::new(source, 6);
        // The device plays a block a second; the drive is gone for 5 s.
        let mut block = vec![0; BLOCK];
        for _ in 0..8 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let from = tokio::time::Instant::now();
            ahead.read_exact(&mut block).await?;
            assert!(from.elapsed() < Duration::from_millis(10), "it had to wait");
        }
        assert_eq!(ahead.read(&mut block).await?, 0, "the end");
        Ok(())
    }

    #[tokio::test]
    async fn everything_arrives_in_order() -> std::io::Result<()> {
        let bytes: Vec<u8> = (0..3_000_000_u32).map(|n| n.to_le_bytes()[0]).collect();
        let mut out = Vec::new();
        ReadAhead::new(std::io::Cursor::new(bytes.clone()), 2)
            .read_to_end(&mut out)
            .await?;
        assert_eq!(out, bytes);
        Ok(())
    }
}
