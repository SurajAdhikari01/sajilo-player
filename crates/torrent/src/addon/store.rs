//! The add-ons the viewer installed, kept in `addons.json` next to the library.

use std::fmt;
use std::path::Path;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use super::{Manifest, base_url};

/// One installed add-on.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstalledAddon {
    /// Its manifest URL; for configured add-ons this holds their settings,
    /// sometimes including account tokens, so it is never logged.
    pub manifest_url: String,
    /// The manifest as last fetched.
    pub manifest: Manifest,
    /// Used for catalogs, metadata, streams and subtitles.
    pub enabled: bool,
    /// May be on this computer or the local network.
    pub allow_local: bool,
}

impl fmt::Debug for InstalledAddon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstalledAddon")
            .field("id", &self.manifest.id)
            .field("version", &self.manifest.version)
            .field("host", &self.host())
            .field("enabled", &self.enabled)
            .field("allow_local", &self.allow_local)
            .finish_non_exhaustive()
    }
}

impl InstalledAddon {
    /// The base URL requests go under.
    #[must_use]
    pub fn base(&self) -> String {
        base_url(&self.manifest_url)
    }

    /// Where it is hosted, for showing without its settings.
    #[must_use]
    pub fn host(&self) -> String {
        reqwest::Url::parse(&self.manifest_url)
            .ok()
            .and_then(|u| {
                u.host_str().map(|h| {
                    u.port()
                        .map_or_else(|| h.to_owned(), |p| format!("{h}:{p}"))
                })
            })
            .unwrap_or_default()
    }

    /// Its settings page, when it has one.
    #[must_use]
    pub fn configure_url(&self) -> Option<String> {
        let hints = &self.manifest.behavior_hints;
        (hints.configurable || hints.configuration_required)
            .then(|| format!("{}/configure", self.base()))
    }

    /// The address and permission requests use.
    #[must_use]
    pub fn target(&self) -> (String, bool) {
        (self.base(), self.allow_local)
    }
}

/// Every installed add-on, in the order they were installed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AddonStore {
    /// The add-ons.
    pub addons: Vec<InstalledAddon>,
}

impl AddonStore {
    /// Reads `path`, or an empty list when it doesn't exist yet.
    ///
    /// # Errors
    /// Fails when the file can't be read or parsed.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Writes `path`, replacing the old file only once the new one is complete.
    ///
    /// # Errors
    /// Fails when the file can't be written.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)
            .with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
    }

    /// The add-on with manifest id `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&InstalledAddon> {
        self.addons.iter().find(|a| a.manifest.id == id)
    }

    /// Mutable access to the add-on with manifest id `id`.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut InstalledAddon> {
        self.addons.iter_mut().find(|a| a.manifest.id == id)
    }

    /// Adds `addon`, or replaces the one with the same id while keeping whether it
    /// was enabled; returns true when it replaced one.
    pub fn upsert(&mut self, addon: InstalledAddon) -> bool {
        if let Some(existing) = self.get_mut(&addon.manifest.id) {
            let enabled = existing.enabled;
            *existing = InstalledAddon { enabled, ..addon };
            true
        } else {
            self.addons.push(addon);
            false
        }
    }

    /// Removes the add-on with id `id`; returns whether it was there.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.addons.len();
        self.addons.retain(|a| a.manifest.id != id);
        self.addons.len() != before
    }

    /// The enabled add-ons that serve `resource` for `kind` and `id`.
    pub fn serving<'a>(
        &'a self,
        resource: &'a str,
        kind: &'a str,
        id: &'a str,
    ) -> impl Iterator<Item = &'a InstalledAddon> {
        self.addons
            .iter()
            .filter(move |a| a.enabled && a.manifest.supports(resource, kind, id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::{ManifestHints, Resource};

    fn addon(id: &str, url: &str) -> InstalledAddon {
        InstalledAddon {
            manifest_url: url.to_owned(),
            manifest: Manifest {
                id: id.to_owned(),
                name: id.to_owned(),
                version: "1.0.0".to_owned(),
                types: vec!["movie".to_owned()],
                resources: vec![Resource {
                    name: "stream".to_owned(),
                    ..Resource::default()
                }],
                ..Manifest::default()
            },
            enabled: true,
            allow_local: false,
        }
    }

    #[test]
    fn installs_updates_and_removes() -> anyhow::Result<()> {
        let mut store = AddonStore::default();
        assert!(!store.upsert(addon("a", "https://a.example.org/manifest.json")));
        store.addons[0].enabled = false;
        let mut newer = addon("a", "https://a.example.org/v2/manifest.json");
        newer.manifest.version = "2.0.0".to_owned();
        assert!(store.upsert(newer));
        assert_eq!(store.addons.len(), 1);
        assert_eq!(store.addons[0].manifest.version, "2.0.0");
        assert!(!store.addons[0].enabled, "updating keeps it switched off");
        assert_eq!(store.serving("stream", "movie", "tt1").count(), 0);
        store.addons[0].enabled = true;
        assert_eq!(store.serving("stream", "movie", "tt1").count(), 1);

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("addons.json");
        store.save(&path)?;
        assert_eq!(AddonStore::load(&path)?, store);
        assert!(store.remove("a"));
        assert!(!store.remove("a"));
        assert_eq!(
            AddonStore::load(&dir.path().join("none.json"))?,
            AddonStore::default()
        );
        Ok(())
    }

    #[test]
    fn hides_settings_in_the_url() {
        let mut configured = addon("c", "https://c.example.org:8443/token=abc123/manifest.json");
        assert_eq!(configured.host(), "c.example.org:8443");
        assert_eq!(configured.base(), "https://c.example.org:8443/token=abc123");
        assert!(!format!("{configured:?}").contains("abc123"));
        assert_eq!(configured.configure_url(), None);
        configured.manifest.behavior_hints = ManifestHints {
            configurable: true,
            ..ManifestHints::default()
        };
        assert_eq!(
            configured.configure_url().as_deref(),
            Some("https://c.example.org:8443/token=abc123/configure")
        );
    }
}
