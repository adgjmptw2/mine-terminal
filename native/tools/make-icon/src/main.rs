//! make-icon <out.ico> [--preview <dir>] <drawing.svg>:<size>,<size>,... ...
//!
//! Renders each drawing at its sizes and writes them as one .ico of PNG images (32 bpp; 256 px stored as 0), largest
//! first. With --preview, each size is also written to <dir>/<size>.png. mine's icon (native/assets/icon/):
//!
//!   cargo run --release --offline -- ../../assets/mine.ico ../../assets/icon/mine-256.svg:256,128,96 \
//!     ../../assets/icon/mine.svg:64,48,40,32,24,20 ../../assets/icon/mine-16.svg:16
//!
//! (from native/tools/make-icon), then rebuild mine-native: build.rs embeds the .ico.

use std::path::Path;

fn render(svg: &[u8], size: u32) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).expect("parse the svg");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).expect("pixmap");
    let s = tree.size();
    let t = resvg::tiny_skia::Transform::from_scale(size as f32 / s.width(), size as f32 / s.height());
    resvg::render(&tree, t, &mut pixmap.as_mut());
    pixmap.encode_png().expect("encode png")
}

fn main() {
    let mut args = std::env::args().skip(1);
    let usage = || -> ! {
        eprintln!("make-icon <out.ico> [--preview <dir>] <drawing.svg>:<size>,<size>,... ...");
        std::process::exit(2)
    };
    let out = args.next().unwrap_or_else(|| usage());
    let mut preview = None;
    let mut images: Vec<(u32, Vec<u8>)> = Vec::new();
    while let Some(a) = args.next() {
        if a == "--preview" {
            preview = Some(args.next().unwrap_or_else(|| usage()));
            continue;
        }
        let (path, sizes) = a.rsplit_once(':').unwrap_or_else(|| usage());
        let svg = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        for s in sizes.split(',') {
            let s: u32 = s.parse().unwrap_or_else(|_| usage());
            assert!((1..=256).contains(&s), "sizes are 1-256 px");
            images.push((s, render(&svg, s)));
        }
    }
    if images.is_empty() {
        usage();
    }
    images.sort_by(|a, b| b.0.cmp(&a.0));
    if images.windows(2).any(|w| w[0].0 == w[1].0) {
        panic!("a size is given twice");
    }
    if let Some(dir) = preview {
        std::fs::create_dir_all(&dir).expect("make the preview folder");
        for (s, png) in &images {
            std::fs::write(Path::new(&dir).join(format!("{s}.png")), png).expect("write a preview");
        }
    }
    let mut ico = vec![0, 0, 1, 0];
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut at = 6 + 16 * images.len();
    for (s, png) in &images {
        let w = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend_from_slice(&[w, w, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(at as u32).to_le_bytes());
        at += png.len();
    }
    for (_, png) in &images {
        ico.extend_from_slice(png);
    }
    std::fs::write(&out, &ico).expect("write the ico");
    println!("{} images, {} bytes -> {out}", images.len(), ico.len());
}
