//! Installing and updating add-ons, and Sajilo's own Torznab server.

use super::{AddonView, AddonsView, CatalogReply, Controller, ServerStatus};

impl Controller {
    /// Starts, stops or restarts Sajilo's Torznab API to match Settings, and hands it
    /// the current indexers.
    pub(super) async fn sync_server(&mut self) {
        let wanted = self.library.settings.torznab_server.clone();
        if wanted.enabled && wanted.api_key.is_empty() {
            self.library.settings.torznab_server.api_key = crate::torznab_server::new_api_key();
            self.dirty = true;
        }
        let wanted = self.library.settings.torznab_server.clone();
        self.server_config
            .send_replace(crate::torznab_server::Config {
                indexers: self.library.settings.indexers.clone(),
                api_key: wanted.api_key.clone(),
                port: wanted.port,
            });
        let running_port = self.server.as_ref().map(|s| s.addr.port());
        if wanted.enabled && running_port == Some(wanted.port) {
            return;
        }
        if let Some(server) = self.server.take() {
            server.stop();
        }
        self.server_status = ServerStatus::default();
        if !wanted.enabled {
            return;
        }
        match crate::torznab_server::start(wanted.port, self.server_config.subscribe()).await {
            Ok(server) => {
                self.server_status.listening = Some(wanted.url());
                self.server = Some(server);
            }
            Err(e) => {
                tracing::warn!(error = %e, "Torznab server");
                self.server_status.error = Some(crate::plain::why(&e));
            }
        }
    }

    pub(super) fn fetch_manifest(&self, url: String, allow_local: bool, updating: Option<String>) {
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = crate::addon::client::manifest(&url, allow_local)
                .await
                .map_err(|e| e.to_string());
            let _closed_receiver_is_fine = tx
                .send(CatalogReply::AddonManifest {
                    url,
                    allow_local,
                    updating,
                    result,
                })
                .await;
        });
    }

    pub(super) fn addon_finished_manifest(
        &mut self,
        url: String,
        allow_local: bool,
        updating: Option<String>,
        result: Result<crate::addon::Manifest, String>,
    ) {
        if let Some(id) = &updating {
            self.addon_busy.retain(|b| b != id);
        } else {
            self.addon_install = self.addon_install.saturating_sub(1);
        }
        let manifest = match result {
            Ok(manifest) => manifest,
            Err(why) => {
                tracing::warn!(error = %why, "add-on manifest");
                self.addon_message = Some((false, format!("Couldn't load the add-on: {why}")));
                return;
            }
        };
        if let Some(id) = updating.filter(|id| *id != manifest.id) {
            self.addon_message = Some((
                false,
                format!(
                    "That URL now serves a different add-on ({}), not {id}.",
                    manifest.id
                ),
            ));
            return;
        }
        let name = manifest.name.clone();
        let version = manifest.version.clone();
        self.addon_shelves.clear();
        let replaced = self.addons.upsert(crate::addon::store::InstalledAddon {
            manifest_url: url,
            manifest,
            enabled: true,
            allow_local,
        });
        self.addon_message = Some((
            true,
            if replaced {
                format!("{name} is up to date ({version}).")
            } else {
                format!("Installed {name} {version}.")
            },
        ));
        self.save_addons();
    }

    pub(super) fn save_addons(&mut self) {
        if let Err(e) = self.addons.save(&self.addons_path) {
            self.last_error = Some(format!(
                "couldn't save the add-on list: {}",
                crate::plain::why(&e)
            ));
        }
    }

    pub(super) fn addons_view(&self) -> AddonsView {
        AddonsView {
            installed: self
                .addons
                .addons
                .iter()
                .map(|a| AddonView {
                    id: a.manifest.id.clone(),
                    name: a.manifest.name.clone(),
                    version: a.manifest.version.clone(),
                    description: a.manifest.description.clone(),
                    logo: a.manifest.logo.clone(),
                    host: a.host(),
                    resources: a.manifest.resource_names(),
                    types: a.manifest.types.clone(),
                    catalogs: a.manifest.catalogs.len(),
                    enabled: a.enabled,
                    allow_local: a.allow_local,
                    configure_url: a.configure_url(),
                    configuration_required: a.manifest.behavior_hints.configuration_required,
                    p2p: a.manifest.behavior_hints.p2p,
                    adult: a.manifest.behavior_hints.adult,
                    test: self.addon_tests.get(&a.manifest.id).cloned(),
                    share_url: crate::addon::shareable_url(&a.manifest_url, a.allow_local),
                })
                .collect(),
            installing: self.addon_install > 0,
            busy: self.addon_busy.clone(),
            message: self.addon_message.clone(),
        }
    }
}
