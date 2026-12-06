//! Build script for embedding Windows executable metadata and icon.

fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("../../assets/sajilo.ico");
        res.set("ProductName", "Sajilo");
        res.set("FileDescription", "Sajilo Media Player");
        res.set("CompanyName", "Suraj Adhikari");
        res.set("LegalCopyright", "Suraj Adhikari");
        res.set("FileVersion", env!("CARGO_PKG_VERSION"));
        res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        if let Err(e) = res.compile() {
            panic!("failed to embed Windows executable metadata: {e}");
        }
    }
}
