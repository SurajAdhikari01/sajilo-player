use std::path::PathBuf;

use crate::sync_bundle::{
    BackupBundle, LanSyncPayload, MergeReport, decrypt_bundle, encrypt_bundle, export_bundle,
    pull_gist, pull_lan_sync, push_gist, start_lan_sync_server,
};
use crate::sync_merge::merge_bundle;

use super::{CatalogReply, Controller};

pub(super) enum BackupReply {
    Exported(Result<PathBuf, String>),
    Imported(Result<BackupBundle, String>),
    CloudPushed(Result<String, String>),
    CloudPulled(Result<BackupBundle, String>),
    LanStarted(Result<(String, u16, tokio::task::JoinHandle<()>), String>),
    LanPulled(Result<LanSyncPayload, String>),
}

impl Controller {
    pub(super) fn export_backup(&mut self, path: PathBuf, include_secrets: bool) {
        let library = self.library_to_save();
        let addons = self.addons.clone();
        let bundle = export_bundle(&library, &addons, include_secrets);
        self.sync_status = Some("Exporting backup…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = tokio::task::spawn_blocking(move || -> anyhow::Result<PathBuf> {
                let json = serde_json::to_string(&bundle)?;
                std::fs::write(&path, json)?;
                Ok(path)
            })
            .await
            .map_err(|e| format!("backup task failed: {e}"))
            .and_then(|r| r.map_err(|e| crate::plain::why(&e)));
            let _ = tx
                .send(CatalogReply::BackupSync(Box::new(BackupReply::Exported(
                    res,
                ))))
                .await;
        });
    }

    pub(super) fn import_backup(&mut self, path: PathBuf) {
        self.sync_status = Some("Importing backup…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = tokio::task::spawn_blocking(move || -> anyhow::Result<BackupBundle> {
                let text = std::fs::read_to_string(&path)?;
                let bundle: BackupBundle = serde_json::from_str(&text)?;
                Ok(bundle)
            })
            .await
            .map_err(|e| format!("import task failed: {e}"))
            .and_then(|r| r.map_err(|e| crate::plain::why(&e)));
            let _ = tx
                .send(CatalogReply::BackupSync(Box::new(BackupReply::Imported(
                    res,
                ))))
                .await;
        });
    }

    pub(super) fn cloud_sync_push(
        &mut self,
        passphrase: String,
        gist_token: String,
        gist_id: Option<String>,
    ) {
        if passphrase.trim().is_empty() || gist_token.trim().is_empty() {
            self.sync_status = Some("Passphrase and GitHub token are required.".to_owned());
            return;
        }
        let bundle = export_bundle(&self.library_to_save(), &self.addons, false);
        self.sync_status = Some("Encrypting and uploading to GitHub Gist…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = async {
                let encrypted = encrypt_bundle(&bundle, &passphrase)?;
                let clean_id = gist_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
                push_gist(gist_token.trim(), clean_id, &encrypted).await
            }
            .await
            .map_err(|e| crate::plain::why(&e));
            let _ = tx
                .send(CatalogReply::BackupSync(Box::new(
                    BackupReply::CloudPushed(res),
                )))
                .await;
        });
    }

    pub(super) fn cloud_sync_pull(
        &mut self,
        passphrase: String,
        gist_token: String,
        gist_id: String,
    ) {
        if passphrase.trim().is_empty() || gist_token.trim().is_empty() || gist_id.trim().is_empty()
        {
            self.sync_status =
                Some("Passphrase, GitHub token, and Gist ID are required.".to_owned());
            return;
        }
        self.sync_status = Some("Downloading and decrypting from GitHub Gist…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = async {
                let encrypted = pull_gist(gist_token.trim(), gist_id.trim()).await?;
                decrypt_bundle(&encrypted, &passphrase)
            }
            .await
            .map_err(|e| crate::plain::why(&e));
            let _ = tx
                .send(CatalogReply::BackupSync(Box::new(
                    BackupReply::CloudPulled(res),
                )))
                .await;
        });
    }

    pub(super) fn start_lan_sync(&mut self) {
        self.stop_lan_sync();
        let pin = random_six_digit_pin();
        let library = self.library_to_save();
        let payload = LanSyncPayload {
            titles: library.titles,
        };
        self.sync_status = Some("Starting LAN sync server…".to_owned());
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = start_lan_sync_server(pin.clone(), payload)
                .await
                .map(|(addr, handle)| (pin, addr.port(), handle))
                .map_err(|e| crate::plain::why(&e));
            let _ = tx
                .send(CatalogReply::BackupSync(Box::new(BackupReply::LanStarted(
                    res,
                ))))
                .await;
        });
    }

    pub(super) fn stop_lan_sync(&mut self) {
        if let Some(handle) = self.lan_sync_task.take() {
            handle.abort();
        }
        self.lan_sync = None;
    }

    pub(super) fn pair_lan_sync(&mut self, addr: String, pin: String) {
        if addr.trim().is_empty() || pin.trim().is_empty() {
            self.sync_status =
                Some("Device address (host:port) and 6-digit PIN are required.".to_owned());
            return;
        }
        self.sync_status = Some(format!("Connecting to {}…", addr.trim()));
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let res = pull_lan_sync(addr.trim(), pin.trim())
                .await
                .map_err(|e| crate::plain::why(&e));
            let _ = tx
                .send(CatalogReply::BackupSync(Box::new(BackupReply::LanPulled(
                    res,
                ))))
                .await;
        });
    }

    /// Merges a backup or another device's titles and says what came of it.
    async fn merge(&mut self, what: &str, bundle: BackupBundle) -> anyhow::Result<()> {
        let before = self.library.settings.clone();
        let report = merge_bundle(&mut self.library, &mut self.addons, bundle);
        self.dirty = true;
        if report.addons_added > 0 {
            self.save_addons_now();
        }
        self.sync_status = Some(format!("{what}: {}.", summary(&report)));
        if report.settings_taken > 0 {
            let merged = std::mem::replace(&mut self.library.settings, before);
            self.settings_rev += 1;
            self.use_settings(merged).await?;
        }
        Ok(())
    }

    pub(super) async fn handle_backup_reply(&mut self, reply: BackupReply) -> anyhow::Result<()> {
        match reply {
            BackupReply::Exported(Ok(path)) => {
                self.sync_status = Some(format!("Backup exported to {}", path.display()));
            }
            BackupReply::Exported(Err(e)) => {
                self.sync_status = Some(format!("Export failed: {e}"));
            }
            BackupReply::Imported(Ok(bundle)) => {
                self.merge("Backup imported", bundle).await?;
            }
            BackupReply::Imported(Err(e)) => {
                self.sync_status = Some(format!("Import failed: {e}"));
            }
            BackupReply::CloudPushed(Ok(gist_id)) => {
                self.sync_status = Some(format!("Encrypted backup uploaded (Gist ID: {gist_id})."));
            }
            BackupReply::CloudPushed(Err(e)) => {
                self.sync_status = Some(format!("Cloud push failed: {e}"));
            }
            BackupReply::CloudPulled(Ok(bundle)) => {
                self.merge("Cloud backup merged", bundle).await?;
            }
            BackupReply::CloudPulled(Err(e)) => {
                self.sync_status = Some(format!("Cloud pull failed: {e}"));
            }
            BackupReply::LanStarted(Ok((pin, port, handle))) => {
                self.lan_sync_task = Some(handle);
                self.lan_sync = Some((pin.clone(), port));
                self.sync_status = Some(format!("Sharing on Wi-Fi (port {port}, PIN {pin})."));
            }
            BackupReply::LanStarted(Err(e)) => {
                self.sync_status = Some(format!("LAN sync failed to start: {e}"));
            }
            BackupReply::LanPulled(Ok(payload)) => {
                let mut bundle = BackupBundle::default();
                bundle.library.titles = payload.titles;
                self.merge("Merged from the other device", bundle).await?;
            }
            BackupReply::LanPulled(Err(e)) => {
                self.sync_status = Some(format!("LAN sync failed: {e}"));
            }
        }
        Ok(())
    }

    fn save_addons_now(&self) {
        let store = self.addons.clone();
        let path = self.addons_path.clone();
        tokio::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || store.save(&path)).await;
        });
    }
}

/// What a merge brought, in words.
fn summary(report: &MergeReport) -> String {
    let parts: Vec<String> = [
        (report.titles_added, "new title"),
        (report.progress_updated, "watched place"),
        (report.addons_added, "new add-on"),
        (report.settings_taken, "setting"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}{}", if *n == 1 { "" } else { "s" }))
    .collect();
    if parts.is_empty() {
        "everything in it was already here".to_owned()
    } else {
        parts.join(", ")
    }
}

fn random_six_digit_pin() -> String {
    use ring::rand::{SecureRandom as _, SystemRandom};
    let rng = SystemRandom::new();
    let mut bytes = [0_u8; 4];
    if rng.fill(&mut bytes).is_ok() {
        let n = u32::from_le_bytes(bytes) % 1_000_000;
        return format!("{n:06}");
    }
    let fallback = crate::library::now_secs() % 1_000_000;
    format!("{fallback:06}")
}
