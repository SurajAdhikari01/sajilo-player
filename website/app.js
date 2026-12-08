// Laptop UI view switcher (Home vs "Who's watching?" profile overlay)
function setSajiloView(view) {
  const modal = document.getElementById("sj-profiles-modal");
  if (modal) {
    modal.classList.toggle("active", view === "profiles");
  }
  document.querySelectorAll(".sj-view-btn").forEach((btn) => {
    btn.classList.toggle("active", btn.getAttribute("data-sj-view") === view);
  });
}

document.querySelectorAll("[data-sj-view]").forEach((el) => {
  el.addEventListener("click", () => {
    setSajiloView(el.getAttribute("data-sj-view"));
  });
});

const profileTrigger = document.getElementById("sj-open-profiles");
if (profileTrigger) {
  profileTrigger.addEventListener("click", () => setSajiloView("profiles"));
}

// Toggle "View other downloads"
const toggleOtherBtn = document.getElementById("toggle-other-dl");
const otherList = document.getElementById("other-dl-list");
if (toggleOtherBtn && otherList) {
  toggleOtherBtn.addEventListener("click", () => {
    const open = otherList.classList.toggle("open");
    toggleOtherBtn.textContent = open ? "Hide other downloads" : "View other downloads";
  });
}

// Auto-detect OS for primary download button
function detectPlatform() {
  const ua = navigator.userAgent.toLowerCase();
  if (ua.includes("win")) {
    return { key: "Setup", label: "Windows (x64)", note: "Per-user installer (.exe) • SmartScreen: More info → Run anyway" };
  }
  if (ua.includes("linux")) {
    return { key: "linux-x64.tar.gz", label: "Linux (x64)", note: "Requires libmpv2 • Arch AUR: yay -S sajilo-bin" };
  }
  return { key: "macos-arm64.zip", label: "macOS (Apple Silicon)", note: "Right-click → Open on first launch • Intel build under View other downloads" };
}

// Resolve latest GitHub release (preferring v0.4.1+ / newest non-draft release)
(async () => {
  const platform = detectPlatform();
  const autoLabel = document.getElementById("auto-dl-label");
  const autoNote = document.getElementById("auto-dl-note");
  const autoBtn = document.getElementById("auto-dl-btn");
  const heroBtn = document.getElementById("hero-dl-label");
  const navBtn = document.getElementById("nav-dl-btn");

  if (autoLabel) autoLabel.textContent = `Download v0.4.1 for ${platform.label}`;
  if (autoNote) autoNote.textContent = platform.note;
  if (heroBtn) heroBtn.textContent = "Download v0.4.1";
  if (navBtn) navBtn.textContent = "Download v0.4.1";

  try {
    const res = await fetch(
      "https://api.github.com/repos/SurajAdhikari01/sajilo-player/releases?per_page=5"
    );
    if (!res.ok) return;
    const releases = await res.json();
    const release = Array.isArray(releases)
      ? releases.find((r) => !r.draft) || releases[0]
      : null;
    if (!release) return;

    const tag = release.tag_name || "v0.4.1";
    if (autoLabel) autoLabel.textContent = `Download ${tag} for ${platform.label}`;
    if (heroBtn) heroBtn.textContent = `Download ${tag}`;
    if (navBtn) navBtn.textContent = `Download ${tag}`;

    const assets = Array.isArray(release.assets) ? release.assets : [];
    const primaryAsset = assets.find((a) => a.name && a.name.includes(platform.key));
    if (autoBtn && primaryAsset && primaryAsset.browser_download_url) {
      autoBtn.setAttribute("href", primaryAsset.browser_download_url);
    }
    document.querySelectorAll("[data-asset]").forEach((el) => {
      const key = el.getAttribute("data-asset");
      const match = assets.find((a) => a.name && a.name.includes(key));
      if (match && match.browser_download_url) {
        el.setAttribute("href", match.browser_download_url);
      }
    });
  } catch (_) {
    // Keep /releases/latest fallback links.
  }
})();
