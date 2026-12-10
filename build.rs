//! Embeds the Windows application manifest (Windows 10 compatibility, per-monitor DPI awareness v2).
//!
//! No resource compiler is involved: this toolchain (windows-gnu, no C preprocessor) cannot run `windres` on .rc
//! files, so the window icon is drawn at run time instead (`src/icon.rs`). The code page stays the system's.

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        use embed_manifest::manifest::ActiveCodePage;
        embed_manifest::embed_manifest(embed_manifest::new_manifest("mine").active_code_page(ActiveCodePage::System))
            .expect("embed the Windows manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
