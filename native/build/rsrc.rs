//! A Windows resource section (`.rsrc`) in a COFF object for the GNU linker, written without a resource compiler
//! (this windows-gnu toolchain has no windres): the app icon (RT_ICON images and the RT_GROUP_ICON with id 1 that
//! gpui loads for its window class, Explorer and shortcuts show the same) and the manifest. One object holds them all,
//! one resource tree. The object's layout is embed-manifest's (crates.io embed-manifest 1.5, MIT), for several
//! resources instead of one. Used by build.rs; its unit tests run in the crate's tests (main.rs).

pub const RT_ICON: u32 = 3;
pub const RT_GROUP_ICON: u32 = 14;
pub const RT_MANIFEST: u32 = 24;
/// en-US, as embed-manifest and rc.exe on an English system give; the loader falls back to it from any language.
const LANG: u32 = 1033;

pub struct Res {
    pub kind: u32,
    pub id: u32,
    pub data: Vec<u8>,
}

/// One image of an .ico file: its directory entry's fields and its bytes (PNG or BMP, as stored).
pub struct IconImage {
    pub width: u8,
    pub height: u8,
    pub colors: u8,
    pub planes: u16,
    pub bit_count: u16,
    pub data: Vec<u8>,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| format!("ico: cut short at byte {at}"))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| format!("ico: cut short at byte {at}"))
}

/// The images of an .ico file (ICONDIR, ICONDIRENTRY each pointing at its bytes).
pub fn parse_ico(ico: &[u8]) -> Result<Vec<IconImage>, String> {
    if u16_at(ico, 0)? != 0 || u16_at(ico, 2)? != 1 {
        return Err("ico: not an icon file".into());
    }
    let count = u16_at(ico, 4)? as usize;
    if count == 0 {
        return Err("ico: no images".into());
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let e = 6 + i * 16;
        let head = ico.get(e..e + 4).ok_or("ico: directory cut short")?;
        let size = u32_at(ico, e + 8)? as usize;
        let offset = u32_at(ico, e + 12)? as usize;
        if size == 0 {
            return Err(format!("ico: image {i} is empty"));
        }
        let data = ico.get(offset..offset.checked_add(size).ok_or("ico: bad size")?).ok_or("ico: image past the end")?;
        let (mut planes, mut bit_count) = (u16_at(ico, e + 4)?, u16_at(ico, e + 6)?);
        // A PNG image's entry may leave these 0; the loader picks images by them, so say what a PNG icon is.
        if data.starts_with(b"\x89PNG\r\n\x1a\n") && (planes == 0 || bit_count == 0) {
            (planes, bit_count) = (1, 32);
        }
        out.push(IconImage { width: head[0], height: head[1], colors: head[2], planes, bit_count, data: data.to_vec() });
    }
    Ok(out)
}

/// The icon as resources: RT_ICON ids 1..=n (the images' bytes) and RT_GROUP_ICON `group_id` (GRPICONDIR, each entry
/// naming its image's id).
pub fn icon_resources(images: Vec<IconImage>, group_id: u32) -> Result<Vec<Res>, String> {
    if images.is_empty() || images.len() > 0xffff {
        return Err(format!("ico: {} images", images.len()));
    }
    let mut group = Vec::with_capacity(6 + images.len() * 14);
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut out = Vec::with_capacity(images.len() + 1);
    for (i, img) in images.into_iter().enumerate() {
        let id = i as u16 + 1;
        group.extend_from_slice(&[img.width, img.height, img.colors, 0]);
        group.extend_from_slice(&img.planes.to_le_bytes());
        group.extend_from_slice(&img.bit_count.to_le_bytes());
        group.extend_from_slice(&(img.data.len() as u32).to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
        out.push(Res { kind: RT_ICON, id: id as u32, data: img.data });
    }
    out.push(Res { kind: RT_GROUP_ICON, id: group_id, data: group });
    Ok(out)
}

fn dir_table(entries: usize) -> [u8; 16] {
    // Characteristics, time stamp (0: reproducible builds), version: all 0; no named entries.
    let mut t = [0; 16];
    t[14..16].copy_from_slice(&(entries as u16).to_le_bytes());
    t
}

fn dir_entry(id: u32, offset: u32, subdirectory: bool) -> [u8; 8] {
    let mut e = [0; 8];
    e[0..4].copy_from_slice(&id.to_le_bytes());
    e[4..8].copy_from_slice(&(offset | if subdirectory { 0x8000_0000 } else { 0 }).to_le_bytes());
    e
}

fn pad8(n: usize) -> usize {
    (n + 7) & !7
}

/// The `.rsrc` section's bytes and where its data entries' RVA fields are (each needs an image-relative relocation
/// to the section). Resources are sorted by type and id, as the loader's binary search needs; ids must be unique
/// and 1-65535 (a set top bit would mean a name).
pub fn section(resources: &[Res]) -> Result<(Vec<u8>, Vec<u32>), String> {
    if resources.is_empty() {
        return Err("rsrc: no resources".into());
    }
    if let Some(r) = resources.iter().find(|r| !(1..=0xffff).contains(&r.kind) || !(1..=0xffff).contains(&r.id)) {
        return Err(format!("rsrc: type {} id {} is out of range", r.kind, r.id));
    }
    let mut sorted: Vec<&Res> = resources.iter().collect();
    sorted.sort_by_key(|r| (r.kind, r.id));
    if sorted.windows(2).any(|w| (w[0].kind, w[0].id) == (w[1].kind, w[1].id)) {
        return Err("rsrc: two resources with the same type and id".into());
    }
    let mut kinds: Vec<u32> = sorted.iter().map(|r| r.kind).collect();
    kinds.dedup();

    // Layout: the type table, each type's id table, each resource's language table, the data entries, the data.
    let type_table = 16 + 8 * kinds.len();
    let id_tables: Vec<usize> = kinds.iter().map(|k| 16 + 8 * sorted.iter().filter(|r| r.kind == *k).count()).collect();
    let lang_tables_at = type_table + id_tables.iter().sum::<usize>();
    let entries_at = lang_tables_at + sorted.len() * (16 + 8);
    let mut data_at = pad8(entries_at + sorted.len() * 16);
    let mut data_offsets = Vec::with_capacity(sorted.len());
    for r in &sorted {
        data_offsets.push(data_at);
        data_at = pad8(data_at + r.data.len());
    }
    if data_at > 0x7fff_ffff {
        return Err("rsrc: too big".into());
    }

    let mut out = Vec::with_capacity(data_at);
    out.extend_from_slice(&dir_table(kinds.len()));
    let mut id_table_at = type_table;
    for (k, size) in kinds.iter().zip(&id_tables) {
        out.extend_from_slice(&dir_entry(*k, id_table_at as u32, true));
        id_table_at += size;
    }
    for k in &kinds {
        let of_kind: Vec<usize> = (0..sorted.len()).filter(|&i| sorted[i].kind == *k).collect();
        out.extend_from_slice(&dir_table(of_kind.len()));
        for i in of_kind {
            out.extend_from_slice(&dir_entry(sorted[i].id, (lang_tables_at + i * 24) as u32, true));
        }
    }
    for i in 0..sorted.len() {
        out.extend_from_slice(&dir_table(1));
        out.extend_from_slice(&dir_entry(LANG, (entries_at + i * 16) as u32, false));
    }
    let mut relocations = Vec::with_capacity(sorted.len());
    for (r, at) in sorted.iter().zip(&data_offsets) {
        relocations.push(out.len() as u32);
        out.extend_from_slice(&(*at as u32).to_le_bytes()); // section offset; the relocation adds the section's RVA
        out.extend_from_slice(&(r.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0; 8]); // code page, reserved
    }
    for (r, at) in sorted.iter().zip(&data_offsets) {
        out.resize(*at, 0);
        out.extend_from_slice(&r.data);
    }
    out.resize(data_at, 0);
    Ok((out, relocations))
}

/// A COFF object with the one `.rsrc` section. `machine` 0x8664 (x86-64, relocation 3 = ADDR32NB), 0x014c (i386, 7),
/// 0xaa64 (arm64, 2).
pub fn object(resources: &[Res], machine: u16) -> Result<Vec<u8>, String> {
    let reloc_type: u16 = match machine {
        0x8664 => 3,
        0x014c => 7,
        0xaa64 => 2,
        _ => return Err(format!("rsrc: unknown machine {machine:#x}")),
    };
    let (data, relocations) = section(resources)?;
    if relocations.len() > u16::MAX as usize {
        return Err("rsrc: too many resources".into());
    }
    let raw_at = 20 + 40;
    let relocs_at = raw_at + data.len();
    let symbols_at = relocs_at + relocations.len() * 10;
    let mut o = Vec::with_capacity(symbols_at + 2 * 18 + 4);
    // File header: machine, 1 section, time stamp 0, symbol table, 2 symbols, no optional header, no flags.
    o.extend_from_slice(&machine.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&(symbols_at as u32).to_le_bytes());
    o.extend_from_slice(&2u32.to_le_bytes());
    o.extend_from_slice(&[0; 4]);
    // Section header: .rsrc, initialized data, 8-byte aligned (as the data in it), read-only.
    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&[0; 8]);
    o.extend_from_slice(&(data.len() as u32).to_le_bytes());
    o.extend_from_slice(&(raw_at as u32).to_le_bytes());
    o.extend_from_slice(&(relocs_at as u32).to_le_bytes());
    o.extend_from_slice(&[0; 4]);
    o.extend_from_slice(&(relocations.len() as u16).to_le_bytes());
    o.extend_from_slice(&[0; 2]);
    o.extend_from_slice(&0x4040_0040u32.to_le_bytes());
    o.extend_from_slice(&data);
    for at in &relocations {
        o.extend_from_slice(&at.to_le_bytes());
        o.extend_from_slice(&0u32.to_le_bytes()); // symbol 0: the section
        o.extend_from_slice(&reloc_type.to_le_bytes());
    }
    // Symbols: the section (static, one auxiliary record with its length and relocation count).
    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&0u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&[0, 0, 3, 1]);
    o.extend_from_slice(&(data.len() as u32).to_le_bytes());
    o.extend_from_slice(&(relocations.len() as u16).to_le_bytes());
    o.extend_from_slice(&[0; 12]);
    // String table: only its own size.
    o.extend_from_slice(&4u32.to_le_bytes());
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16le(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([b[at], b[at + 1]])
    }
    fn u32le(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    /// Walks the section as the loader does: type -> id -> language -> data entry -> bytes.
    fn find<'a>(sec: &'a [u8], kind: u32, id: u32) -> Option<&'a [u8]> {
        let step = |table: usize, want: u32| -> Option<u32> {
            let n = u16le(sec, table + 12) as usize + u16le(sec, table + 14) as usize;
            (0..n).map(|i| table + 16 + i * 8).find(|&e| u32le(sec, e) == want).map(|e| u32le(sec, e + 4))
        };
        let ids = step(0, kind)?;
        assert!(ids & 0x8000_0000 != 0);
        let langs = step((ids & 0x7fff_ffff) as usize, id)?;
        assert!(langs & 0x8000_0000 != 0);
        let langs = (langs & 0x7fff_ffff) as usize;
        assert_eq!(u16le(sec, langs + 14), 1);
        let entry = u32le(sec, langs + 20) as usize;
        assert!(entry & 0x8000_0000 == 0);
        let (at, len) = (u32le(sec, entry) as usize, u32le(sec, entry + 4) as usize);
        assert_eq!(at % 8, 0, "data is 8-byte aligned");
        Some(&sec[at..at + len])
    }

    fn ico(images: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0];
        out.extend_from_slice(&(images.len() as u16).to_le_bytes());
        let mut at = 6 + 16 * images.len();
        for (w, data) in images {
            out.extend_from_slice(&[*w, *w, 0, 0, 1, 0, 32, 0]);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(at as u32).to_le_bytes());
            at += data.len();
        }
        for (_, data) in images {
            out.extend_from_slice(data);
        }
        out
    }

    #[test]
    fn icon_group_and_manifest_are_found_where_the_loader_looks() {
        let file = ico(&[(16, b"sixteen"), (0, b"two hundred fifty-six px")]);
        let images = parse_ico(&file).unwrap();
        assert_eq!(images.len(), 2);
        assert_eq!(images[1].width, 0);
        let mut res = vec![Res { kind: RT_MANIFEST, id: 1, data: b"<assembly/>".to_vec() }];
        res.extend(icon_resources(images, 1).unwrap());
        let (sec, relocs) = section(&res).unwrap();
        assert_eq!(relocs.len(), 4, "one relocation per data entry");
        assert_eq!(find(&sec, RT_MANIFEST, 1).unwrap(), b"<assembly/>");
        assert_eq!(find(&sec, RT_ICON, 1).unwrap(), b"sixteen");
        assert_eq!(find(&sec, RT_ICON, 2).unwrap(), b"two hundred fifty-six px");
        let group = find(&sec, RT_GROUP_ICON, 1).unwrap();
        assert_eq!((u16le(group, 0), u16le(group, 2), u16le(group, 4)), (0, 1, 2));
        // Second entry: 256 px stored as 0, 32 bpp, its size, image id 2.
        let e = 6 + 14;
        assert_eq!(group[e], 0);
        assert_eq!(u16le(group, e + 6), 32);
        assert_eq!(u32le(group, e + 8), 24);
        assert_eq!(u16le(group, e + 12), 2);
        // Type table sorted by id (the loader's binary search).
        assert_eq!([u32le(&sec, 16), u32le(&sec, 24), u32le(&sec, 32)], [RT_ICON, RT_GROUP_ICON, RT_MANIFEST]);
    }

    #[test]
    fn object_has_one_section_and_its_relocations() {
        let res = vec![Res { kind: RT_MANIFEST, id: 1, data: vec![7; 13] }];
        let obj = object(&res, 0x8664).unwrap();
        assert_eq!(u16le(&obj, 0), 0x8664);
        assert_eq!(u16le(&obj, 2), 1);
        let (size, raw, relocs, nrel) = (u32le(&obj, 36) as usize, u32le(&obj, 40) as usize, u32le(&obj, 44) as usize, u16le(&obj, 52));
        assert_eq!((raw, nrel), (60, 1));
        assert_eq!(relocs, raw + size);
        let (sec, at) = section(&res).unwrap();
        assert_eq!(&obj[raw..raw + size], &sec[..]);
        assert_eq!(u32le(&obj, relocs), at[0]);
        assert_eq!(u16le(&obj, relocs + 8), 3, "ADDR32NB");
        let symbols = u32le(&obj, 8) as usize;
        assert_eq!(symbols, relocs + 10);
        assert_eq!(&obj[symbols..symbols + 8], b".rsrc\0\0\0");
        assert_eq!(obj.len(), symbols + 36 + 4);
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(parse_ico(b"not an icon").is_err());
        assert!(parse_ico(&[0, 0, 1, 0, 0, 0]).is_err(), "no images");
        let mut cut = ico(&[(16, b"abc")]);
        cut.truncate(cut.len() - 1);
        assert!(parse_ico(&cut).is_err(), "image past the end");
        let dup = vec![Res { kind: RT_ICON, id: 1, data: vec![] }, Res { kind: RT_ICON, id: 1, data: vec![] }];
        assert!(section(&dup).is_err());
        assert!(section(&[]).is_err(), "nothing to write");
        assert!(section(&[Res { kind: RT_ICON, id: 0x1_0000, data: vec![] }]).is_err(), "id past 16 bits");
        assert!(section(&[Res { kind: 0, id: 1, data: vec![] }]).is_err());
        assert!(icon_resources(vec![], 1).is_err());
        let empty = ico(&[(16, b"")]);
        assert!(parse_ico(&empty).is_err(), "an empty image");
        let res = vec![Res { kind: RT_MANIFEST, id: 1, data: vec![] }];
        assert!(object(&res, 0x1234).is_err());
    }

    #[test]
    fn a_png_entry_without_planes_or_depth_is_read_as_32_bpp() {
        let mut file = ico(&[(16, b"\x89PNG\r\n\x1a\nrest")]);
        file[6 + 4..6 + 8].fill(0);
        let img = &parse_ico(&file).unwrap()[0];
        assert_eq!((img.planes, img.bit_count), (1, 32));
    }

    /// The icon build.rs embeds: every size Windows asks for at 100-200 %, each a 32 bpp PNG.
    #[test]
    fn mine_ico_has_every_size() {
        let images = parse_ico(include_bytes!("../assets/mine.ico")).unwrap();
        let sizes: Vec<u32> = images.iter().map(|i| if i.width == 0 { 256 } else { i.width as u32 }).collect();
        for want in [16, 20, 24, 32, 40, 48, 64, 256] {
            assert!(sizes.contains(&want), "{want} px missing: {sizes:?}");
        }
        for i in &images {
            assert_eq!(i.width, i.height);
            assert!(i.data.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert_eq!((i.planes, i.bit_count), (1, 32));
        }
    }
}
