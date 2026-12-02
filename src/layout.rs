//! Partition table (GPT / MBR) reader and map statistics for display.
use std::io::{Read, Seek, SeekFrom};

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub index: u32,
    pub start: u64,
    pub len: u64,
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Table {
    Gpt,
    Mbr,
    None,
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn guid(b: &[u8]) -> String {
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{}",
        u32le(b, 0),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        b[8],
        b[9],
        b[10..16]
            .iter()
            .map(|x| format!("{x:02X}"))
            .collect::<String>()
    )
}

fn gpt_kind(g: &str) -> String {
    match g {
        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B" => "EFI System".into(),
        "0FC63DAF-8483-4772-8E79-3D69D8477DE4" => "Linux ファイルシステム".into(),
        "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709" => "Linux root (x86-64)".into(),
        "B921B045-1DF0-41C3-AF44-4C6F280D3FAE" => "Linux root (ARM64)".into(),
        "72EC70A6-CF74-40E6-BD49-4BDA08E8F224" => "Linux root (RISC-V 64)".into(),
        "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F" => "Linux swap".into(),
        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7" => "Microsoft 基本データ (FAT/NTFS)".into(),
        "21686148-6449-6E6F-744E-656564454649" => "BIOS boot / HSS payload".into(),
        "E6D6D379-F507-44C2-A23C-238F2A3DF928" => "Linux LVM".into(),
        "A19D880F-05FC-4D3B-A006-743F0F84911E" => "Linux RAID".into(),
        _ => format!("GUID {g}"),
    }
}

fn mbr_kind(t: u8) -> String {
    match t {
        0x01 | 0x04 | 0x06 | 0x0E => "FAT16".into(),
        0x0B | 0x0C => "FAT32".into(),
        0x07 => "NTFS/exFAT".into(),
        0x05 | 0x0F | 0x85 => "拡張".into(),
        0x82 => "Linux swap".into(),
        0x83 => "Linux".into(),
        0x8E => "Linux LVM".into(),
        0xDA => "非 FS データ".into(),
        0xEF => "EFI System".into(),
        _ => format!("type 0x{t:02X}"),
    }
}

/// Reads the partition table from the start of an image. Unknown or damaged
/// tables yield `Table::None`; this is informational only.
pub fn read(img: &mut (impl Read + Seek), size: u64) -> (Table, Vec<Part>) {
    let mut head = vec![0u8; (64 * 1024).min(size as usize)];
    if img.seek(SeekFrom::Start(0)).is_err() || img.read_exact(&mut head).is_err() {
        return (Table::None, vec![]);
    }
    if head.len() < 512 || head[510] != 0x55 || head[511] != 0xAA {
        return (Table::None, vec![]);
    }
    let protective = (0..4).any(|i| head[446 + i * 16 + 4] == 0xEE);
    if protective {
        for sector in [512u64, 4096] {
            if let Some(parts) = gpt(img, &head, sector, size) {
                return (Table::Gpt, parts);
            }
        }
        return (Table::None, vec![]);
    }
    let mut parts = Vec::new();
    for i in 0..4 {
        let e = &head[446 + i * 16..446 + i * 16 + 16];
        let (t, lba, n) = (e[4], u32le(e, 8) as u64, u32le(e, 12) as u64);
        if t != 0 && n != 0 {
            parts.push(Part {
                index: i as u32 + 1,
                start: lba * 512,
                len: n * 512,
                name: String::new(),
                kind: mbr_kind(t),
            });
        }
    }
    (Table::Mbr, parts)
}

fn gpt(img: &mut (impl Read + Seek), head: &[u8], sector: u64, size: u64) -> Option<Vec<Part>> {
    let h = head.get(sector as usize..sector as usize + 92)?;
    if &h[..8] != b"EFI PART" {
        return None;
    }
    let (lba, count, esize) = (u64le(h, 72), u32le(h, 80) as u64, u32le(h, 84) as u64);
    if !(128..=4096).contains(&esize) || count == 0 || count > 1024 {
        return None;
    }
    let mut buf = vec![0u8; (count * esize) as usize];
    img.seek(SeekFrom::Start(lba.checked_mul(sector)?)).ok()?;
    img.read_exact(&mut buf).ok()?;
    let mut parts = Vec::new();
    for i in 0..count as usize {
        let e = &buf[i * esize as usize..(i + 1) * esize as usize];
        if e[..16].iter().all(|&b| b == 0) {
            continue;
        }
        let (first, last) = (u64le(e, 32), u64le(e, 40));
        if last < first {
            continue;
        }
        let name: Vec<u16> = e[56..128]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        let start = first * sector;
        parts.push(Part {
            index: i as u32 + 1,
            start,
            len: ((last + 1) * sector).min(size.max(start)) - start,
            name: String::from_utf16_lossy(&name),
            kind: gpt_kind(&guid(&e[..16])),
        });
    }
    Some(parts)
}

/// Bytes of `spans` overlapping `[start, start+len)`.
pub fn overlap(spans: &[(u64, u64)], start: u64, len: u64) -> u64 {
    let end = start.saturating_add(len);
    spans
        .iter()
        .map(|&(a, l)| {
            let (s, e) = (a.max(start), (a + l).min(end));
            e.saturating_sub(s)
        })
        .sum()
}

/// Fraction of each of `n` equal buckets covered by `spans`.
pub fn density(spans: &[(u64, u64)], size: u64, n: usize) -> Vec<f32> {
    let mut out = vec![0f64; n];
    if size == 0 || n == 0 {
        return vec![0.0; n];
    }
    let bucket = size as f64 / n as f64;
    for &(a, l) in spans {
        let (s, e) = (a as f64, (a + l) as f64);
        let (i0, i1) = ((s / bucket) as usize, ((e / bucket).ceil() as usize).min(n));
        for (i, slot) in out.iter_mut().enumerate().take(i1).skip(i0) {
            let (bs, be) = (i as f64 * bucket, (i + 1) as f64 * bucket);
            *slot += (e.min(be) - s.max(bs)).max(0.0);
        }
    }
    out.into_iter()
        .map(|v| (v / bucket).clamp(0.0, 1.0) as f32)
        .collect()
}

/// Image offset reached after `done` mapped bytes have been processed.
pub fn position(spans: &[(u64, u64)], mut done: u64) -> Option<u64> {
    for &(a, l) in spans {
        if done < l {
            return Some(a + done);
        }
        done -= l;
    }
    spans.last().map(|&(a, l)| a + l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn mbr_and_stats() {
        let mut img = vec![0u8; 4096];
        img[510] = 0x55;
        img[511] = 0xAA;
        let e = 446;
        img[e + 4] = 0x0C;
        img[e + 8..e + 12].copy_from_slice(&2u32.to_le_bytes());
        img[e + 12..e + 16].copy_from_slice(&4u32.to_le_bytes());
        let (t, p) = read(&mut Cursor::new(&img), 4096);
        assert_eq!(t, Table::Mbr);
        assert_eq!(
            (p[0].start, p[0].len, p[0].kind.as_str()),
            (1024, 2048, "FAT32")
        );
        let spans = [(0, 512), (1536, 512)];
        assert_eq!(overlap(&spans, 1024, 2048), 512);
        assert_eq!(density(&spans, 2048, 4), vec![1.0, 0.0, 0.0, 1.0]);
        assert_eq!(position(&spans, 600), Some(1624));
    }

    #[test]
    fn gpt_entry() {
        let mut img = vec![0u8; 64 * 1024];
        img[510] = 0x55;
        img[511] = 0xAA;
        img[446 + 4] = 0xEE;
        img[512..520].copy_from_slice(b"EFI PART");
        img[512 + 72..512 + 80].copy_from_slice(&2u64.to_le_bytes());
        img[512 + 80..512 + 84].copy_from_slice(&1u32.to_le_bytes());
        img[512 + 84..512 + 88].copy_from_slice(&128u32.to_le_bytes());
        let e = 1024;
        // Linux filesystem GUID 0FC63DAF-8483-4772-8E79-3D69D8477DE4
        img[e..e + 16].copy_from_slice(&[
            0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47,
            0x7D, 0xE4,
        ]);
        img[e + 32..e + 40].copy_from_slice(&40u64.to_le_bytes());
        img[e + 40..e + 48].copy_from_slice(&79u64.to_le_bytes());
        for (i, c) in "rootfs".encode_utf16().enumerate() {
            img[e + 56 + i * 2..e + 58 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        let (t, p) = read(&mut Cursor::new(&img), img.len() as u64);
        assert_eq!(t, Table::Gpt);
        assert_eq!(p[0].name, "rootfs");
        assert_eq!(p[0].kind, "Linux ファイルシステム");
        assert_eq!((p[0].start, p[0].len), (40 * 512, 40 * 512));
    }
}
