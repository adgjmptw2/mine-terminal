//! The exe's Windows resources without a resource compiler (this windows-gnu toolchain has no windres): the app
//! icon (assets/mine.ico, made by tools/make-icon; gpui loads the icon group with id 1 for its window class, so the
//! title bar, taskbar, Alt+Tab, Explorer and shortcuts all show it) and the manifest gpui ships
//! (resources/windows/gpui.manifest.xml): Windows 10, per-monitor DPI v2, segment heap, common controls 6. One COFF
//! object with one resource tree (build/rsrc.rs). On MSVC only the manifest, through embed-manifest.

#[path = "build/rsrc.rs"]
mod rsrc;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/rsrc.rs");
    println!("cargo:rerun-if-changed=assets/mine.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    use embed_manifest::manifest::{ActiveCodePage, HeapType};
    let manifest =
        embed_manifest::new_manifest("mine-native").active_code_page(ActiveCodePage::System).heap_type(HeapType::SegmentHeap);
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        embed_manifest::embed_manifest(manifest).expect("embed the Windows manifest");
        return;
    }
    let machine: u16 = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => 0x8664,
        Ok("x86") => 0x014c,
        Ok("aarch64") => 0xaa64,
        other => panic!("no resource object for target arch {other:?}"),
    };
    let ico = std::fs::read("assets/mine.ico").expect("read assets/mine.ico");
    let mut resources = rsrc::parse_ico(&ico).and_then(|images| rsrc::icon_resources(images, 1)).expect("assets/mine.ico");
    resources.push(rsrc::Res { kind: rsrc::RT_MANIFEST, id: 1, data: manifest.to_string().into_bytes() });
    let object = rsrc::object(&resources, machine).expect("the resource object");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("mine-resources.o");
    std::fs::write(&out, object).expect("write the resource object");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
