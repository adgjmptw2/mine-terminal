//! The Windows manifest gpui ships (resources/windows/gpui.manifest.xml) without a resource compiler: Windows 10,
//! per-monitor DPI v2, segment heap, common controls 6. Same approach as mine's build.rs.

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        use embed_manifest::manifest::{ActiveCodePage, HeapType};
        embed_manifest::embed_manifest(
            embed_manifest::new_manifest("mine-native").active_code_page(ActiveCodePage::System).heap_type(HeapType::SegmentHeap),
        )
        .expect("embed the Windows manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
