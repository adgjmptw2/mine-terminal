//! The background picture: a PNG, JPEG or WebP the user picks, checked (type from its first bytes, at most 10 MB
//! and 5120×2880 pixels, so a small file cannot decode into hundreds of MB) and copied into the data folder as
//! `wallpaper.<ext>`. The page loads it from there.

use std::path::Path;

pub mod random;

pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 5120 * 2880;
const NAMES: [&str; 3] = ["wallpaper.png", "wallpaper.jpg", "wallpaper.webp"];
const TMP: &str = "wallpaper.tmp";

/// "png", "jpg" or "webp" from the file's first bytes.
pub fn kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn be16(b: &[u8], i: usize) -> Option<u32> {
    Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as u32)
}
fn le16(b: &[u8], i: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as u32)
}
fn le24(b: &[u8], i: usize) -> Option<u32> {
    let s = b.get(i..i + 3)?;
    Some(s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16)
}

/// Width and height from the image header.
pub fn dims(b: &[u8]) -> Option<(u32, u32)> {
    match kind(b)? {
        "png" => {
            // IHDR comes first: width and height are big-endian u32 at 16 and 20.
            let w = u32::from_be_bytes(b.get(16..20)?.try_into().ok()?);
            let h = u32::from_be_bytes(b.get(20..24)?.try_into().ok()?);
            Some((w, h))
        }
        "jpg" => {
            let mut i = 2;
            while i + 9 < b.len() {
                if b[i] != 0xff {
                    return None;
                }
                let m = b[i + 1];
                if m == 0xff {
                    i += 1;
                    continue;
                }
                // Start-of-frame markers (not DHT C4, JPG C8, DAC CC) carry the size.
                if (0xc0..=0xcf).contains(&m) && ![0xc4, 0xc8, 0xcc].contains(&m) {
                    return Some((be16(b, i + 7)?, be16(b, i + 5)?));
                }
                if m == 0xd8 || (0xd0..=0xd7).contains(&m) || m == 0x01 {
                    i += 2;
                    continue;
                }
                i += 2 + be16(b, i + 2)? as usize;
            }
            None
        }
        _ => match b.get(12..16)? {
            b"VP8 " => Some((le16(b, 26)? & 0x3fff, le16(b, 28)? & 0x3fff)),
            b"VP8L" => {
                let s = b.get(21..25)?;
                let w = 1 + (s[0] as u32 | ((s[1] as u32 & 0x3f) << 8));
                let h = 1 + ((s[1] as u32 >> 6) | (s[2] as u32) << 2 | ((s[3] as u32 & 0x0f) << 10));
                Some((w, h))
            }
            b"VP8X" => Some((1 + le24(b, 24)?, 1 + le24(b, 27)?)),
            _ => None,
        },
    }
}

/// Checks `src` and copies it into `data_dir` as `wallpaper.tmp`, leaving any earlier picture alone. Returns the
/// name `install` gives it.
pub fn stage(src: &Path, data_dir: &Path) -> Result<&'static str, String> {
    let len = std::fs::metadata(src).map_err(|e| e.to_string())?.len();
    if len > MAX_BYTES {
        return Err(format!("그림이 너무 큽니다 ({} MB, 10 MB까지)", len / (1024 * 1024)));
    }
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    stage_bytes(&bytes, data_dir)
}

/// `stage` for a picture already read (mine-native reads it once, decodes those bytes, then stages them).
pub fn stage_bytes(bytes: &[u8], data_dir: &Path) -> Result<&'static str, String> {
    stage_bytes_as(bytes, data_dir, TMP)
}

/// `stage_bytes` into a file of the caller's own (`tmp`, in `data_dir`): requests running side by side never share
/// one. `install_from` puts it in place.
pub fn stage_bytes_as(bytes: &[u8], data_dir: &Path, tmp: &str) -> Result<&'static str, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("그림이 너무 큽니다 ({} MB, 10 MB까지)", bytes.len() / (1024 * 1024)));
    }
    let name = match kind(bytes) {
        Some("png") => NAMES[0],
        Some("jpg") => NAMES[1],
        Some("webp") => NAMES[2],
        _ => return Err("PNG, JPEG, WebP 그림만 됩니다".into()),
    };
    let (w, h) = dims(bytes).ok_or("그림 크기를 읽지 못했습니다")?;
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_PIXELS {
        return Err(format!("그림이 너무 큽니다 ({w}×{h}, 5120×2880까지)"));
    }
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    std::fs::write(data_dir.join(tmp), bytes).map_err(|e| e.to_string())?;
    Ok(name)
}

/// The picture on the Windows desktop now: what Windows reports, else the copy it keeps for the desktop
/// (`Themes\\TranscodedWallpaper`, a JPEG without an extension). None for a plain colour or a slideshow gap.
pub fn desktop() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SystemParametersInfoW};
    let mut buf = [0u16; 1024];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr().cast(), 0) };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    let reported = (ok != 0 && len > 0).then(|| std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len])));
    reported.filter(|p| p.is_file()).or_else(|| {
        let p = std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Microsoft")
            .join("Windows")
            .join("Themes")
            .join("TranscodedWallpaper");
        p.is_file().then_some(p)
    })
}

/// Puts the staged picture in place as `name`, then removes an earlier picture of another type. A failed rename
/// leaves the earlier picture as it was.
pub fn install(name: &str, data_dir: &Path) -> Result<(), String> {
    install_from(TMP, name, data_dir)
}

/// `install` from a staged file of the caller's own (`stage_bytes_as`).
pub fn install_from(tmp: &str, name: &str, data_dir: &Path) -> Result<(), String> {
    std::fs::rename(data_dir.join(tmp), data_dir.join(name)).map_err(|e| e.to_string())?;
    for n in NAMES.iter().filter(|n| **n != name) {
        let _ = std::fs::remove_file(data_dir.join(n));
    }
    Ok(())
}

/// Drops a staged picture that was not used.
pub fn unstage(data_dir: &Path) {
    let _ = std::fs::remove_file(data_dir.join(TMP));
}

/// Removes the picture (any of the names).
pub fn clear(data_dir: &Path) {
    for n in NAMES {
        let _ = std::fs::remove_file(data_dir.join(n));
    }
}

pub fn content_type(name: &str) -> &'static str {
    if name.ends_with(".png") {
        "image/png"
    } else if name.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    fn jpg(w: u16, h: u16) -> Vec<u8> {
        let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0, 16];
        b.extend([0u8; 14]);
        b.extend([0xff, 0xc0, 0, 17, 8]);
        b.extend(h.to_be_bytes());
        b.extend(w.to_be_bytes());
        b.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        b
    }

    fn webp_vp8x(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        b.extend(&(w - 1).to_le_bytes()[..3]);
        b.extend(&(h - 1).to_le_bytes()[..3]);
        b
    }

    #[test]
    fn reads_sizes() {
        assert_eq!(dims(&png(1920, 1080)), Some((1920, 1080)));
        assert_eq!(dims(&jpg(2560, 1440)), Some((2560, 1440)));
        assert_eq!(dims(&webp_vp8x(3840, 2160)), Some((3840, 2160)));
        assert_eq!(kind(b"GIF89a"), None);
        assert_eq!(dims(&[0xff, 0xd8, 0xff]), None);
    }

    #[test]
    fn stages_installs_and_refuses() {
        let d = std::env::temp_dir().join(format!("nook-wp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("in.png");
        std::fs::write(&src, png(1920, 1080)).unwrap();
        let data = d.join("data");
        assert_eq!(stage(&src, &data), Ok("wallpaper.png"));
        assert_eq!(install("wallpaper.png", &data), Ok(()));
        assert!(data.join("wallpaper.png").exists());
        // Staging a JPEG leaves the PNG until it is installed; then the JPEG replaces it.
        std::fs::write(&src, jpg(800, 600)).unwrap();
        assert_eq!(stage(&src, &data), Ok("wallpaper.jpg"));
        assert!(data.join("wallpaper.png").exists());
        assert_eq!(install("wallpaper.jpg", &data), Ok(()));
        assert!(!data.join("wallpaper.png").exists() && !data.join(TMP).exists());
        // A staged picture that is not used goes away and the installed one stays.
        stage(&src, &data).unwrap();
        unstage(&data);
        assert!(!data.join(TMP).exists() && data.join("wallpaper.jpg").exists());
        // Too many pixels, not a picture: refused before anything is written.
        std::fs::write(&src, png(8000, 8000)).unwrap();
        assert!(stage(&src, &data).is_err());
        std::fs::write(&src, b"not a picture").unwrap();
        assert!(stage(&src, &data).is_err());
        assert!(!data.join(TMP).exists());
        clear(&data);
        assert!(!data.join("wallpaper.jpg").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
