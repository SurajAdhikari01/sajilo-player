//! Lets the linker find libmpv where Homebrew installs it.

fn main() {
    for dir in ["/opt/homebrew/lib", "/usr/local/lib"] {
        if std::path::Path::new(dir).join("libmpv.dylib").exists() {
            println!("cargo:rustc-link-search=native={dir}");
        }
    }
}
