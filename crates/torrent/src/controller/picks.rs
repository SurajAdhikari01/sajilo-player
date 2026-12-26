//! Choosing what a torrent downloads, and deleting what was watched, without
//! holding up the controller: both wait on the drive, which can take seconds.

use std::collections::{BTreeMap, HashSet};

use super::{CatalogReply, Controller};
use crate::engine::{Engine, TorrentHandle};

/// What a torrent should do from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pick {
    /// The files to download.
    pub files: HashSet<usize>,
    /// It shared enough: stay paused.
    pub rest: bool,
    /// Files to delete, with the bytes each frees.
    pub delete: BTreeMap<usize, u64>,
}

/// A [`Pick`] carried out.
#[derive(Debug)]
pub(super) struct Picked {
    show: String,
    /// The files that are gone, with the bytes each freed.
    deleted: BTreeMap<usize, u64>,
    result: anyhow::Result<()>,
}

async fn carry_out(
    engine: &Engine,
    handle: &TorrentHandle,
    pick: Pick,
    deleted: &mut BTreeMap<usize, u64>,
) -> anyhow::Result<()> {
    engine.settle(handle, &pick.files, pick.rest).await?;
    for (file_id, freed) in pick.delete {
        Engine::delete_file(handle, file_id).await?;
        deleted.insert(file_id, freed);
    }
    Ok(())
}

impl Controller {
    /// Has a torrent do as `pick` says, in the background. One at a time for each
    /// torrent: a newer pick waits, in place of any that waited before it.
    pub(super) fn pick_files(&mut self, show: &str, handle: &TorrentHandle, pick: Pick) {
        if let Some(next) = self.picks.get_mut(show) {
            *next = Some(pick);
            return;
        }
        if pick.delete.is_empty() && !self.engine.needs_settling(handle, &pick.files, pick.rest) {
            return;
        }
        self.picks.insert(show.to_owned(), None);
        let engine = self.engine.clone();
        let tx = self.catalog_tx.clone();
        let (show, handle) = (show.to_owned(), handle.clone());
        tokio::spawn(async move {
            let mut deleted = BTreeMap::new();
            let result = carry_out(&engine, &handle, pick, &mut deleted).await;
            let picked = Picked {
                show,
                deleted,
                result,
            };
            let _closed_receiver_is_fine = tx.send(CatalogReply::Picked(picked)).await;
        });
    }

    pub(super) async fn on_picked(&mut self, picked: Picked) -> anyhow::Result<()> {
        let Picked {
            show,
            deleted,
            result,
        } = picked;
        let next = self.picks.remove(&show).flatten();
        if let Err(e) = result {
            tracing::warn!(show, error = format!("{e:#}"), "choosing a torrent's files");
        }
        for (&file_id, &freed) in &deleted {
            tracing::info!(show, file_id, freed, "deleted watched episode");
            if let Some(download) = self.library.download_mut(&show) {
                download.deleted.insert(file_id);
            }
            self.library.bytes_freed = self.library.bytes_freed.saturating_add(freed);
            self.dirty = true;
        }
        // Started again while it was being deleted: fetch it back.
        if let Some((playing, file_id)) = self.playing.clone()
            && playing == show
            && deleted.contains_key(&file_id)
        {
            return self.play(&show, file_id).await;
        }
        if let Some(mut next) = next
            && let Some(handle) = self.loaded.get(&show).map(|l| l.handle.clone())
        {
            next.delete
                .retain(|file_id, _| !deleted.contains_key(file_id));
            self.pick_files(&show, &handle, next);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::time::Duration;

    use super::Pick;
    use crate::controller::CatalogReply;
    use crate::controller::leave::tests::with_replies;

    fn pick(files: &[usize], delete: &[usize]) -> Pick {
        Pick {
            files: files.iter().copied().collect(),
            rest: false,
            delete: delete.iter().map(|&f| (f, 5)).collect::<BTreeMap<_, _>>(),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_newest_pick_wins_and_deleted_files_are_noted() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut c, mut replies) = Box::pin(with_replies(dir.path())).await?;
        let mut info = b"d5:filesld6:lengthi5e4:pathl8:S1E1.mkveed6:lengthi5e4:pathl8:S1E2.mkveee4:name4:Show12:piece lengthi16384e6:pieces20:".to_vec();
        info.extend_from_slice(&[7; 20]);
        info.push(b'e');
        let path = dir.path().join("show.torrent");
        std::fs::write(&path, crate::webseed::torrent_file(&info, &[]))?;
        let source = path.to_string_lossy().into_owned();
        let handle = c.engine.add(&source).await?;
        handle.wait_until_initialized().await?;
        let id = handle.info_hash().as_string();
        Box::pin(c.register(&source, handle.clone(), None)).await?;
        c.picks.clear();

        c.pick_files(&id, &handle, pick(&[0], &[1]));
        c.pick_files(&id, &handle, pick(&[0, 1], &[]));
        c.pick_files(&id, &handle, pick(&[1], &[1]));
        assert_eq!(
            c.picks.get(&id),
            Some(&Some(pick(&[1], &[1]))),
            "only the newest waits"
        );
        while c.picks.contains_key(&id) {
            let reply =
                tokio::time::timeout(Duration::from_secs(20), replies.catalog.recv()).await?;
            if let Some(CatalogReply::Picked(picked)) = reply {
                Box::pin(c.on_picked(picked)).await?;
            }
        }
        let chosen: HashSet<usize> = handle
            .only_files()
            .unwrap_or_default()
            .into_iter()
            .collect();
        assert_eq!(chosen, HashSet::from([1]));
        assert_eq!(c.library.bytes_freed, 5, "deleted once, not twice");
        assert!(c.library.is_deleted(&id, 1));
        Ok(())
    }
}
