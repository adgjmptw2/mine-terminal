//! The random picture, the way Aynx's random wallpaper works: konachan.net lists 40 random safe-rated 16:9 pictures
//! of at least 1920×1080, nook checks them again itself, and downloads one through Windows' curl.exe (hidden). Only
//! when the button is pressed: nothing runs by itself. Nothing about the user is sent (no cookies, User-Agent "nook").
//!
//! The addresses in the answer are someone else's text: only `https://konachan.net/...` is opened, redirects are
//! not followed, and the picture's type is taken from its bytes later (`wallpaper::stage`), not from the answer.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;

use serde_json::Value;

const API: &str = "https://konachan.net/post.json?limit=40&tags=width%3A%3E%3D1920+height%3A%3E%3D1080+ratio%3A16%3A9+rating%3Asafe+order%3Arandom";
const HOST: &str = "https://konachan.net/";
const MIN_W: u64 = 1920;
const MIN_H: u64 = 1080;
/// ±2 %: rounded sizes like 1366×768 pass, 16:10 and 21:9 do not.
const RATIO_TOLERANCE: f64 = 0.02;
const MAX_LIST: u64 = 4 * 1024 * 1024;
/// The list is random already; a second ask covers a page where nothing passed.
const ATTEMPTS: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: u64,
    pub url: String,
}

/// Only konachan.net over https, and nothing curl or a shell could read as more than one address.
fn allowed(url: &str) -> bool {
    url.starts_with(HOST) && url.len() < 2048 && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\' && b != b'#')
}

fn is_16_9(w: u64, h: u64) -> bool {
    h > 0 && ((w as f64 / h as f64) / (16.0 / 9.0) - 1.0).abs() <= RATIO_TOLERANCE
}

/// Big enough and 16:9 (checked for whichever copy is downloaded: the site's JPEG may be smaller).
fn shape_ok(w: u64, h: u64) -> bool {
    w >= MIN_W && h >= MIN_H && is_16_9(w, h)
}

/// Fits nook's own caps (`wallpaper::MAX_BYTES`, `MAX_PIXELS`). A size of 0 means "not given": checked after download.
fn fits(w: u64, h: u64, bytes: u64) -> bool {
    // Sizes come from someone else's JSON: a product past u64 is simply too big.
    w > 0 && h > 0 && w.checked_mul(h).is_some_and(|px| px <= super::MAX_PIXELS) && bytes <= super::MAX_BYTES
}

fn candidate(p: &Value) -> Option<Candidate> {
    let n = |k: &str| p.get(k).and_then(Value::as_u64).unwrap_or(0);
    let s = |k: &str| p.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let (id, w, h) = (p.get("id").and_then(Value::as_u64)?, n("width"), n("height"));
    if !shape_ok(w, h) || s("rating") != Some("s") {
        return None;
    }
    // The original when it fits; else the site's JPEG copy (its size 0 = the original is a JPEG already).
    let url = if fits(w, h, n("file_size")) {
        s("file_url")
    } else if n("jpeg_file_size") > 0
        && shape_ok(n("jpeg_width"), n("jpeg_height"))
        && fits(n("jpeg_width"), n("jpeg_height"), n("jpeg_file_size"))
    {
        s("jpeg_url")
    } else {
        None
    }?;
    allowed(url).then(|| Candidate { id, url: url.to_string() })
}

/// The usable pictures in an answer, in order. None when the answer is not a list.
pub fn candidates(json: &[u8]) -> Option<Vec<Candidate>> {
    let list: Vec<Value> = serde_json::from_slice(json).ok()?;
    Some(list.iter().filter_map(candidate).collect())
}

pub fn source_page(id: u64) -> String {
    format!("https://konachan.net/post/show/{id}")
}

/// A number in 0..n (n > 0). The list is random already, so this need not be strong.
fn pick(n: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    (h.finish() % n as u64) as usize
}

/// Runs curl on `url` and returns its body (at most `cap` bytes, counted as they arrive: an answer without a
/// length is cut off too) and the HTTP status. The process is in a kill-on-close job, so it ends with nook.
fn get(url: &str, timeout: &str, cap: u64) -> Result<(Vec<u8>, String), String> {
    let mut c = crate::paths::curl();
    // -g: no [] {} globbing; --proto: https only; no -L, so a redirect is a failure (its status is not 200).
    c.args(["-s", "-g", "--proto", "=https", "-A", "mine", "-m", timeout, "-w", "\n%{http_code}", "--", url]);
    let mut child = c
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl을 실행하지 못했습니다: {e}"))?;
    let _job = crate::procmon::Job::new(true).inspect(|j| {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(j.raw(), child.as_raw_handle() as _)
        };
    });
    let mut out = Vec::new();
    let read = child.stdout.take().map(|s| s.take(cap + 16).read_to_end(&mut out));
    // The body, then "\n" and three digits: anything longer than cap + 4 did not fit. Only then is curl stopped;
    // otherwise it is waited for, so its exit code tells a whole answer from one cut off by the time limit (whose
    // status still says 200).
    let over = out.len() as u64 > cap + 4;
    if over {
        let _ = child.kill();
    }
    let whole = child.wait().is_ok_and(|s| s.success());
    read.transpose().map_err(|e| e.to_string())?;
    if over {
        return Err("too big".into());
    }
    if !whole {
        return Ok((Vec::new(), "000".into()));
    }
    let cut = out.iter().rposition(|b| *b == b'\n').unwrap_or(0);
    let code = String::from_utf8_lossy(out.get(cut + 1..).unwrap_or_default()).trim().to_string();
    out.truncate(cut);
    Ok((out, code))
}

fn list() -> Result<Vec<u8>, String> {
    match get(API, "20", MAX_LIST) {
        Ok((body, code)) if code == "200" => Ok(body),
        Ok((_, code)) if code == "000" || code.is_empty() => Err("konachan.net에 접속하지 못했습니다".into()),
        Ok((_, code)) => Err(format!("konachan.net 응답 {code}")),
        Err(e) if e == "too big" => Err("konachan.net 목록이 너무 큽니다".into()),
        Err(e) => Err(e),
    }
}

fn download(url: &str, dest: &Path) -> Result<(), String> {
    let body = match get(url, "120", super::MAX_BYTES) {
        Ok((body, code)) if code == "200" && !body.is_empty() => body,
        Ok((_, code)) if code == "000" || code.is_empty() => {
            return Err("그림을 받지 못했습니다 (연결 끊김 또는 시간 초과)".into());
        }
        Ok((_, code)) => return Err(format!("그림을 받지 못했습니다 (응답 {code})")),
        Err(e) if e == "too big" => return Err("그림이 너무 큽니다 (10 MB까지)".into()),
        Err(e) => return Err(e),
    };
    std::fs::write(dest, body).map_err(|e| e.to_string())
}

/// Lists, picks and downloads one picture to `dest`. Returns its post page (the "출처" link). Blocking: call it
/// from a thread of its own.
pub fn fetch(dest: &Path) -> Result<String, String> {
    for _ in 0..ATTEMPTS {
        let found = candidates(&list()?).ok_or("konachan.net 응답을 읽지 못했습니다")?;
        if found.is_empty() {
            continue;
        }
        let c = &found[pick(found.len())];
        download(&c.url, dest)?;
        return Ok(source_page(c.id));
    }
    Err("조건(16:9, 1920×1080 이상)에 맞는 그림이 없었습니다. 잠시 뒤 다시 눌러 보세요".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[
      {"id":1,"width":1920,"height":1080,"rating":"s","file_size":540475,"file_url":"https://konachan.net/image/a/Konachan.com%20-%201.jpg","jpeg_url":"https://konachan.net/image/a/1.jpg"},
      {"id":2,"width":4075,"height":2292,"rating":"s","file_size":12000000,"file_url":"https://konachan.net/image/b/2.png","jpeg_url":"https://konachan.net/jpeg/b/2.jpg","jpeg_width":4075,"jpeg_height":2292,"jpeg_file_size":3000000},
      {"id":3,"width":1920,"height":1200,"rating":"s","file_size":1,"file_url":"https://konachan.net/image/c/3.jpg"},
      {"id":4,"width":1920,"height":1080,"rating":"q","file_size":1,"file_url":"https://konachan.net/image/d/4.jpg"},
      {"id":5,"width":1920,"height":1080,"rating":"s","file_size":1,"file_url":"https://evil.example/5.jpg"},
      {"id":6,"width":1920,"height":1080,"rating":"s","file_size":1,"file_url":"https://konachan.net.evil.example/6.jpg"},
      {"id":7,"width":1280,"height":720,"rating":"s","file_size":1,"file_url":"https://konachan.net/image/g/7.jpg"},
      {"id":8,"width":7680,"height":4320,"rating":"s","file_size":9000000,"file_url":"https://konachan.net/image/h/8.png","jpeg_url":"https://konachan.net/jpeg/h/8.jpg","jpeg_width":7680,"jpeg_height":4320,"jpeg_file_size":5000000},
      {"id":9,"width":1920,"height":1080,"rating":"s","file_size":1,"file_url":"https://konachan.net/image/i/9 -o x.jpg"},
      {"id":10,"width":1366,"height":768,"rating":"s","file_size":1,"file_url":"http://konachan.net/image/j/10.jpg"},
      {"id":11,"width":17179869184,"height":9663676416,"rating":"s","file_size":1,"file_url":"https://konachan.net/image/k/11.jpg"},
      {"id":12,"width":3840,"height":2160,"rating":"s","file_size":15000000,"file_url":"https://konachan.net/image/l/12.png","jpeg_url":"https://konachan.net/jpeg/l/12.jpg","jpeg_width":1280,"jpeg_height":800,"jpeg_file_size":500000},
      {"id":13,"width":3840,"height":2160,"rating":"s","file_size":15000000,"file_url":"https://konachan.net/image/m/13.png","jpeg_url":"https://konachan.net/jpeg/m/13.jpg","jpeg_width":4294967296,"jpeg_height":4294967296,"jpeg_file_size":1000},
      "not a post",
      {"width":1920}
    ]"#;

    #[test]
    fn keeps_only_safe_16_9_pictures_on_konachan_that_fit() {
        let got = candidates(LIST.as_bytes()).unwrap();
        // 1: the original. 2: original over 10 MB, its JPEG copy fits. 3: 16:10. 4: not safe. 5, 6: other hosts.
        // 7: too small. 8: too many pixels either way. 9: a space in the address. 10: not https (and too small).
        // 11: sizes whose product is past u64. 12: the JPEG copy is small and 16:10. 13: the JPEG copy's sizes overflow.
        assert_eq!(
            got,
            vec![
                Candidate { id: 1, url: "https://konachan.net/image/a/Konachan.com%20-%201.jpg".into() },
                Candidate { id: 2, url: "https://konachan.net/jpeg/b/2.jpg".into() },
            ]
        );
        assert_eq!(candidates(b"{\"error\":1}"), None);
        assert_eq!(candidates(b"[]"), Some(vec![]));
    }

    #[test]
    fn ratio_and_address_rules() {
        assert!(is_16_9(1920, 1080) && is_16_9(1366, 768) && is_16_9(3200, 1800));
        assert!(!is_16_9(1920, 1200) && !is_16_9(2560, 1080) && !is_16_9(1920, 0));
        assert!(allowed("https://konachan.net/image/x/y.png"));
        for bad in [
            "https://konachan.net@evil.example/x",
            "https://konachan.network/x",
            "http://konachan.net/x",
            "file:///C:/x",
            "https://konachan.net/a\\b",
            "https://konachan.net/a\nb",
            "https://konachan.net/a b",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
        assert_eq!(source_page(7), "https://konachan.net/post/show/7");
        assert!((0..50).all(|_| pick(3) < 3));
    }

    /// One real fetch from konachan.net (network): `cargo test --lib real_fetch -- --ignored`.
    #[test]
    #[ignore]
    fn real_fetch() {
        let d = std::env::temp_dir().join(format!("nook-rnd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let dl = d.join("wallpaper.dl");
        let t = std::time::Instant::now();
        let source = fetch(&dl).unwrap();
        let len = std::fs::metadata(&dl).unwrap().len();
        let name = crate::wallpaper::stage(&dl, &d.join("data")).unwrap();
        let dims = crate::wallpaper::dims(&std::fs::read(&dl).unwrap());
        eprintln!("{source} {name} {len} bytes {dims:?} in {} ms", t.elapsed().as_millis());
        let _ = std::fs::remove_dir_all(&d);
    }
}
