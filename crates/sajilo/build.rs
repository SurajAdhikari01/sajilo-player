//! Build script for embedding Windows executable metadata and icon.

/// Embeds the icon and version info; a failure fails the build with its error.
#[cfg(windows)]
fn main() -> std::io::Result<()> {
    let mut res = winres::WindowsResource::new();
    res.set_icon("../../assets/sajilo.ico");
    res.set("ProductName", "Sajilo");
    res.set("FileDescription", "Sajilo Media Player");
    res.set("CompanyName", "Suraj Adhikari");
    res.set("LegalCopyright", "Suraj Adhikari");
    res.set("FileVersion", env!("CARGO_PKG_VERSION"));
    res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
    res.compile()
}

/// Nothing to embed outside Windows.
#[cfg(not(windows))]
fn main() {}
