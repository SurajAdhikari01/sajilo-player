//! In-app updates from the project's GitHub releases.
//!
//! [`check`] asks GitHub for the latest release and returns it when it is newer than
//! the running version and has a package for this platform. [`download_and_install`]
//! fetches that package, unpacks it with the system's own tools (`ditto` on macOS,
//! `tar` elsewhere, which on Windows 10+ also reads zip files) and swaps it in place:
//!
//! - macOS: the whole `Sajilo.app` is replaced (the old one is renamed aside first).
//! - Windows and Linux: each file next to the executable is renamed to `*.old` and
//!   the new one copied in; Windows allows renaming a running exe or loaded DLL.
//!
//! The caller then quits and starts [`Installed::relaunch`]; leftovers from the
//! previous version are removed by [`clean_up`] on the next start.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, bail};
use serde::Deserialize;

/// GitHub repository that publishes releases.
pub const REPOSITORY: &str = "SurajAdhikari01/sajilo-player";

const USER_AGENT: &str = concat!("Sajilo/", env!("CARGO_PKG_VERSION"));

/// A newer release that can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Version without the leading `v`, e.g. `0.2.0`.
    pub version: String,
    /// Release notes (Markdown).
    pub notes: String,
    /// The release's page on GitHub.
    pub page_url: String,
    /// Download URL of this platform's package.
    pub asset_url: String,
    /// Expected byte size of the release asset (0 when unknown).
    pub size: u64,
    /// Set when this copy can't replace itself (a distro package, Flatpak,
    /// Snap or `AppImage`, or a folder the user can't write to): how to update
    /// it instead. The release page is the way to get it.
    pub manual: Option<&'static str>,
}

/// How a Linux copy of Sajilo was installed, as far as updating it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinuxInstall {
    /// Unpacked from the release archive into a folder the user owns.
    Archive,
    /// Flatpak, Snap or a system package: updated by the store or package manager.
    Managed(&'static str),
    /// An `AppImage`: replaced by downloading the new one.
    AppImage,
    /// In a folder the user can't write to.
    ReadOnly,
}

/// Works out how a Linux copy was installed from its path, the sandbox
/// variables set (`FLATPAK_ID`, `SNAP`, `APPIMAGE`) and whether its folder is
/// writable.
#[must_use]
pub fn linux_install(exe: &Path, env_set: impl Fn(&str) -> bool, writable: bool) -> LinuxInstall {
    if env_set("FLATPAK_ID") {
        return LinuxInstall::Managed("Flatpak");
    }
    if env_set("SNAP") {
        return LinuxInstall::Managed("Snap");
    }
    if env_set("APPIMAGE") {
        return LinuxInstall::AppImage;
    }
    if ["/usr/", "/nix/store/", "/gnu/store/"]
        .iter()
        .any(|dir| exe.starts_with(dir))
    {
        return LinuxInstall::Managed("your package manager");
    }
    if writable {
        LinuxInstall::Archive
    } else {
        LinuxInstall::ReadOnly
    }
}

/// What to tell the viewer instead of updating in place, or `None` when the
/// copy can replace itself.
#[must_use]
pub fn manual_update(install: LinuxInstall) -> Option<&'static str> {
    match install {
        LinuxInstall::Archive => None,
        LinuxInstall::Managed("Flatpak") => {
            Some("Update Sajilo with Flatpak or your software store.")
        }
        LinuxInstall::Managed("Snap") => Some("Update Sajilo with Snap or your software store."),
        LinuxInstall::Managed(_) => Some("Update Sajilo with your package manager."),
        LinuxInstall::AppImage => Some("Download the new version from the release page."),
        LinuxInstall::ReadOnly => Some(
            "Sajilo's folder isn't writable, so download the new version from the release page.",
        ),
    }
}

/// On macOS, a standalone binary outside a `.app` bundle cannot replace itself
/// from the release `.app` (its executable links `@executable_path/../libs/`).
fn macos_manual(exe: &Path) -> Option<&'static str> {
    if running_bundle(exe).is_some() {
        None
    } else {
        Some(
            "This copy isn't inside Sajilo.app, so download the new version from the release page.",
        )
    }
}

/// [`manual_update`] for this running copy.
fn manual_here() -> Option<&'static str> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        return macos_manual(&exe);
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    let dir = exe.parent()?;
    let probe = dir.join(".sajilo-write-test");
    let writable = std::fs::write(&probe, b"").is_ok();
    let _absent_is_fine = std::fs::remove_file(&probe);
    manual_update(linux_install(
        &exe,
        |name| std::env::var_os(name).is_some(),
        writable,
    ))
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Clone, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// The end of this platform's package name in a release, if releases have one.
#[must_use]
pub const fn asset_suffix() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("-macos-arm64.zip")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("-macos-x64.zip")
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(".exe")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("-linux-x64.tar.gz")
    } else {
        None
    }
}

/// `1.2.3` (a leading `v` is allowed) as numbers; extra parts such as `-beta` end it.
fn parse_version(text: &str) -> Vec<u64> {
    text.trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .map_while(|part| part.parse().ok())
        .collect()
}

/// Whether `candidate` is a later version than `current`. The finished version
/// comes after its previews (`0.8.0-preview.2`).
#[must_use]
pub fn is_newer(current: &str, candidate: &str) -> bool {
    let (mut a, mut b) = (parse_version(current), parse_version(candidate));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    let preview = |version: &str| version.contains('-');
    !b.is_empty() && (b > a || (b == a && preview(current) && !preview(candidate)))
}

fn client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(timeout)
        .build()?)
}

/// The latest release when it is newer than `current` and has a package for this
/// platform; `Ok(None)` when up to date.
///
/// # Errors
/// Fails on network errors or an unexpected answer from GitHub.
pub async fn check(current: &str) -> anyhow::Result<Option<Release>> {
    let Some(suffix) = asset_suffix() else {
        return Ok(None);
    };
    let release: GithubRelease = client(Duration::from_secs(15))?
        .get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("contacting GitHub")?
        .error_for_status()
        .context("asking GitHub for the latest release")?
        .json()
        .await
        .context("reading the release")?;
    Ok(pick(current, suffix, release).map(|mut release| {
        release.manual = manual_here();
        release
    }))
}

fn pick(current: &str, suffix: &str, release: GithubRelease) -> Option<Release> {
    if release.draft || release.prerelease || !is_newer(current, &release.tag_name) {
        return None;
    }
    let asset = if suffix == ".exe" {
        release
            .assets
            .iter()
            .find(|a| {
                a.name.starts_with("Sajilo-Setup-")
                    && std::path::Path::new(&a.name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            })
            .or_else(|| {
                release
                    .assets
                    .iter()
                    .find(|a| a.name.ends_with("-windows-x64.zip"))
            })
            .cloned()?
    } else {
        release
            .assets
            .into_iter()
            .find(|a| a.name.ends_with(suffix))?
    };
    Some(Release {
        version: release.tag_name.trim_start_matches('v').to_owned(),
        notes: release.body.unwrap_or_default(),
        page_url: release.html_url,
        asset_url: asset.browser_download_url,
        size: asset.size,
        manual: None,
    })
}

/// What to start once the old version has quit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    program: PathBuf,
    args: Vec<String>,
}

impl Installed {
    /// Starts the new version.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    pub fn relaunch(&self) -> anyhow::Result<()> {
        Command::new(&self.program)
            .args(&self.args)
            .spawn()
            .with_context(|| format!("starting {}", self.program.display()))?;
        Ok(())
    }
}

/// Downloads `release` and puts it in place of the running app.
///
/// # Errors
/// Fails when the download, unpacking or replacing files fails (for example when
/// the app sits in a folder the user cannot write to).
pub async fn download_and_install(release: &Release) -> anyhow::Result<Installed> {
    if let Some(how) = release.manual {
        bail!("{how}");
    }
    let work = std::env::temp_dir().join(format!("sajilo-update-{}", release.version));
    let _absent_is_fine = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).context("making a folder for the update")?;
    let name = release
        .asset_url
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("update.zip");
    let archive = work.join(name);
    let bytes = client(Duration::from_secs(600))?
        .get(&release.asset_url)
        .send()
        .await
        .context("downloading the update")?
        .error_for_status()
        .context("downloading the update")?
        .bytes()
        .await
        .context("downloading the update")?;
    if release.size > 0 && bytes.len() as u64 != release.size {
        bail!(
            "downloaded size mismatch: got {} bytes, expected {}",
            bytes.len(),
            release.size
        );
    }
    std::fs::write(&archive, &bytes).context("saving the update")?;
    if cfg!(windows) && name.to_ascii_lowercase().ends_with(".exe") {
        return Ok(Installed {
            program: archive,
            args: vec![
                "/VERYSILENT".to_owned(),
                "/SUPPRESSMSGBOXES".to_owned(),
                "/NORESTART".to_owned(),
                "/CLOSEAPPLICATIONS".to_owned(),
                "/RESTARTAPPLICATIONS".to_owned(),
            ],
        });
    }
    let unpacked = work.join("unpacked");
    std::fs::create_dir_all(&unpacked)?;
    let installed = tokio::task::spawn_blocking(move || {
        unpack(&archive, &unpacked)?;
        replace_running_app(&unpacked)
    })
    .await
    .context("installing the update")??;
    let _cleanup_is_best_effort = std::fs::remove_dir_all(&work);
    Ok(installed)
}

fn run(command: &mut Command) -> anyhow::Result<()> {
    let status = command
        .status()
        .with_context(|| format!("running {command:?}"))?;
    if !status.success() {
        bail!("{command:?} failed ({status})");
    }
    Ok(())
}

fn unpack(archive: &Path, into: &Path) -> anyhow::Result<()> {
    if cfg!(target_os = "macos") {
        // ditto keeps the app bundle's permissions and signature intact.
        run(Command::new("ditto")
            .arg("-x")
            .arg("-k")
            .arg(archive)
            .arg(into))
    } else {
        run(Command::new("tar")
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(into))
    }
}

/// The first directory entry under `dir` whose name matches.
fn find_entry(dir: &Path, matches: impl Fn(&str) -> bool) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(&matches))
}

/// The `.app` bundle the running program lives in, if any.
fn running_bundle(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

fn replace_running_app(unpacked: &Path) -> anyhow::Result<Installed> {
    let exe = std::env::current_exe().context("finding the running program")?;
    if cfg!(target_os = "macos") {
        let new_app = find_entry(unpacked, |n| {
            Path::new(n)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        })
        .context("the update has no app bundle")?;
        if let Some(app) = running_bundle(&exe) {
            return replace_bundle(&app, &new_app);
        }
        // A bare binary cannot safely take Contents/MacOS/sajilo alone because
        // the release binary links @executable_path/../libs/libmpv.2.dylib.
        bail!("this copy isn't inside Sajilo.app; download the new version from the release page");
    }
    let folder =
        find_entry(unpacked, |n| n.starts_with("Sajilo")).unwrap_or_else(|| unpacked.into());
    let files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .context("reading the update")?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    let exe_name = exe
        .file_name()
        .context("the running program has no file name")?;
    if !files.iter().any(|f| f.file_name() == Some(exe_name)) {
        bail!("the update does not contain {}", exe_name.to_string_lossy());
    }
    replace_files(&files, exe.parent().context("no program folder")?)?;
    Ok(Installed {
        program: exe,
        args: Vec::new(),
    })
}

/// Copies the new bundle next to the old one, then swaps them by renaming.
fn replace_bundle(app: &Path, new_app: &Path) -> anyhow::Result<Installed> {
    let parent = app.parent().context("the app has no folder")?;
    let staging = parent.join(".Sajilo-update.app");
    let old = parent.join(".Sajilo-old.app");
    for leftover in [&staging, &old] {
        let _absent_is_fine = std::fs::remove_dir_all(leftover);
    }
    run(Command::new("ditto").arg(new_app).arg(&staging)).with_context(|| {
        format!(
            "copying the update into {} (is it writable?)",
            parent.display()
        )
    })?;
    std::fs::rename(app, &old).context("moving the old version aside")?;
    if let Err(e) = std::fs::rename(&staging, app) {
        let _restore_is_best_effort = std::fs::rename(&old, app);
        return Err(e).context("putting the new version in place");
    }
    let _cleanup_is_best_effort = std::fs::remove_dir_all(&old);
    Ok(Installed {
        program: PathBuf::from("open"),
        args: vec!["-n".to_owned(), app.to_string_lossy().into_owned()],
    })
}

/// Puts each of `files` into `dir`, renaming any file it replaces to `*.old`.
fn replace_files(files: &[PathBuf], dir: &Path) -> anyhow::Result<()> {
    for file in files {
        let name = file.file_name().context("update file without a name")?;
        let target = dir.join(name);
        if target.exists() {
            let old = old_name(&target);
            let _absent_is_fine = std::fs::remove_file(&old);
            std::fs::rename(&target, &old).with_context(|| {
                format!(
                    "moving {} aside (is the folder writable?)",
                    target.display()
                )
            })?;
        }
        std::fs::copy(file, &target).with_context(|| format!("writing {}", target.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if let Ok(meta) = std::fs::metadata(file) {
                let _keep_copied_mode = std::fs::set_permissions(
                    &target,
                    std::fs::Permissions::from_mode(meta.permissions().mode()),
                );
            }
        }
    }
    Ok(())
}

fn old_name(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".old");
    PathBuf::from(name)
}

/// Removes what the last update left behind: `*.old` files next to the program and
/// a renamed-aside macOS bundle. Call once at start.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Some(parent) = running_bundle(&exe).as_deref().and_then(Path::parent) {
        let _absent_is_fine = std::fs::remove_dir_all(parent.join(".Sajilo-old.app"));
    }
    let Some(dir) = exe.parent() else {
        return;
    };
    if let Ok(entries) = std::fs::read_dir(dir) {
        for path in entries.filter_map(Result::ok).map(|e| e.path()) {
            if path.extension().is_some_and(|e| e == "old") {
                let _in_use_is_fine = std::fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.1.0", "v0.2.0"));
        assert!(is_newer("0.8.0-preview.1", "v0.8.0"));
        assert!(!is_newer("0.8.0", "v0.8.0-preview.1"));
        assert!(!is_newer("0.8.0", "v0.8.0"));
        assert!(is_newer("0.1.0", "0.1.1"));
        assert!(is_newer("0.9.0", "0.10.0"));
        assert!(is_newer("0.1", "0.1.1"));
        assert!(!is_newer("0.1.0", "v0.1.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.1.0", "nightly"));
    }

    fn release(tag: &str, assets: &[&str]) -> GithubRelease {
        GithubRelease {
            tag_name: tag.into(),
            html_url: "https://example.invalid/r".into(),
            body: Some("notes".into()),
            draft: false,
            prerelease: false,
            assets: assets
                .iter()
                .map(|n| GithubAsset {
                    name: (*n).into(),
                    browser_download_url: format!("https://example.invalid/{n}"),
                    size: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn picks_this_platforms_package_of_a_newer_release() {
        let assets = [
            "Sajilo-v0.2.0-macos-arm64.zip",
            "Sajilo-Setup-0.2.0.exe",
            "Sajilo-v0.2.0-windows-x64.zip",
        ];
        let found = pick("0.1.0", ".exe", release("v0.2.0", &assets));
        assert_eq!(
            found.map(|r| (r.version, r.asset_url)),
            Some((
                "0.2.0".into(),
                "https://example.invalid/Sajilo-Setup-0.2.0.exe".into()
            ))
        );
        assert!(pick("0.2.0", "-windows-x64.zip", release("v0.2.0", &assets)).is_none());
        assert!(pick("0.1.0", "-linux-x64.tar.gz", release("v0.2.0", &assets)).is_none());
        let mut pre = release("v0.3.0", &assets);
        pre.prerelease = true;
        assert!(pick("0.1.0", "-windows-x64.zip", pre).is_none());
    }

    #[test]
    fn knows_when_linux_copies_update_elsewhere() {
        let none = |_: &str| false;
        let home = Path::new("/home/a/Sajilo/sajilo");
        assert_eq!(linux_install(home, none, true), LinuxInstall::Archive);
        assert_eq!(manual_update(LinuxInstall::Archive), None);
        assert_eq!(linux_install(home, none, false), LinuxInstall::ReadOnly);
        assert_eq!(
            linux_install(Path::new("/usr/bin/sajilo"), none, true),
            LinuxInstall::Managed("your package manager")
        );
        assert_eq!(
            linux_install(Path::new("/app/bin/sajilo"), |v| v == "FLATPAK_ID", true),
            LinuxInstall::Managed("Flatpak")
        );
        assert_eq!(
            linux_install(Path::new("/tmp/.mount_x/sajilo"), |v| v == "APPIMAGE", true),
            LinuxInstall::AppImage
        );
        for install in [
            LinuxInstall::Managed("Snap"),
            LinuxInstall::AppImage,
            LinuxInstall::ReadOnly,
        ] {
            assert!(manual_update(install).is_some());
        }
    }

    #[test]
    fn picks_the_intel_mac_package() {
        let assets = [
            "Sajilo-v0.2.0-macos-arm64.zip",
            "Sajilo-v0.2.0-macos-x64.zip",
        ];
        let found = pick("0.1.0", "-macos-x64.zip", release("v0.2.0", &assets));
        assert_eq!(
            found.map(|r| r.asset_url),
            Some("https://example.invalid/Sajilo-v0.2.0-macos-x64.zip".into())
        );
    }

    #[test]
    fn finds_the_enclosing_app_bundle() {
        let exe = Path::new("/Applications/Sajilo.app/Contents/MacOS/sajilo");
        assert_eq!(
            running_bundle(exe),
            Some(PathBuf::from("/Applications/Sajilo.app"))
        );
        assert_eq!(running_bundle(Path::new("/usr/local/bin/sajilo")), None);
    }

    #[test]
    fn macos_bare_binary_requires_manual_update() {
        let app_exe = Path::new("/Applications/Sajilo.app/Contents/MacOS/sajilo");
        assert_eq!(macos_manual(app_exe), None);
        assert!(macos_manual(Path::new("/Users/me/.local/bin/sajilo")).is_some());
    }
}
