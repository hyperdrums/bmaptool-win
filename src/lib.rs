#![deny(unsafe_code)]
pub mod aligned;
pub mod disks;
pub mod job;
pub mod layout;
#[cfg(windows)]
mod physical;
use roxmltree::{Document, Node, ParsingOptions};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};

pub const MAX_XML: usize = 32 * 1024 * 1024;
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub struct Error(pub i32, pub String);
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self(5, e.to_string())
    }
}
fn invalid(s: &str) -> Error {
    Error(2, s.into())
}
type Hash = [u8; 32];
fn hash(s: &str) -> Result<Hash> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("invalid SHA-256"));
    }
    let mut h = [0; 32];
    for (i, b) in h.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
    }
    Ok(h)
}
fn number(s: &str) -> Result<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("invalid decimal integer"));
    }
    s.parse().map_err(|_| invalid("integer overflow"))
}
fn named(n: Node, s: &str) -> bool {
    n.has_tag_name(s) && n.tag_name().namespace().is_none()
}
fn scalar<'a>(n: Node<'a, '_>) -> Result<&'a str> {
    let mut children = n.children();
    let v = children.next().filter(Node::is_text).and_then(|n| n.text());
    if children.next().is_some() {
        return Err(invalid("expected plain text"));
    }
    v.map(str::trim).ok_or_else(|| invalid("missing scalar"))
}
/// `ImageSize` declared by a bmap, for previewing a bmap without its image.
/// The full structure and file checksum are still validated by `Plan::parse`.
pub fn bmap_image_size(bytes: &[u8]) -> Result<u64> {
    if bytes.len() > MAX_XML {
        return Err(invalid("bmap too large"));
    }
    let xml = std::str::from_utf8(bytes).map_err(|_| invalid("bmap must be UTF-8"))?;
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 400_000,
            ..Default::default()
        },
    )
    .map_err(|e| Error(2, e.to_string()))?;
    let n = doc
        .root_element()
        .children()
        .find(|n| named(*n, "ImageSize"))
        .ok_or_else(|| invalid("missing ImageSize"))?;
    number(scalar(n)?)
}

#[derive(Debug)]
struct Range {
    offset: u64,
    len: u64,
    hash: Option<Hash>,
}
#[derive(Debug)]
pub struct Plan {
    size: u64,
    ranges: Vec<Range>,
}
impl Plan {
    pub fn full(size: u64) -> Result<Self> {
        if size == 0 {
            return Err(invalid("empty image"));
        }
        Ok(Self {
            size,
            ranges: vec![Range {
                offset: 0,
                len: size,
                hash: None,
            }],
        })
    }
    pub fn parse(bytes: &[u8], size: u64) -> Result<Self> {
        if bytes.len() > MAX_XML || size == 0 {
            return Err(invalid("bmap too large or image empty"));
        }
        let xml = std::str::from_utf8(bytes).map_err(|_| invalid("bmap must be UTF-8"))?;
        let doc = Document::parse_with_options(
            xml,
            ParsingOptions {
                allow_dtd: false,
                nodes_limit: 400_000,
                ..Default::default()
            },
        )
        .map_err(|e| Error(2, e.to_string()))?;
        let root = doc.root_element();
        if !named(root, "bmap")
            || root.attribute("version") != Some("2.0")
            || root.attributes().len() != 1
        {
            return Err(invalid("expected bmap version 2.0"));
        }
        let names = [
            "ImageSize",
            "BlockSize",
            "BlocksCount",
            "MappedBlocksCount",
            "ChecksumType",
            "BmapFileChecksum",
            "BlockMap",
        ];
        let mut fields = [None; 7];
        for n in root.children() {
            if n.is_text() && !n.text().unwrap_or("").trim().is_empty() {
                return Err(invalid("unexpected text"));
            }
            if !n.is_element() {
                continue;
            }
            let i = names
                .iter()
                .position(|s| named(n, s))
                .ok_or_else(|| invalid("unexpected element"))?;
            if fields[i].replace(n).is_some() || n.attributes().len() != 0 {
                return Err(invalid("duplicate field or unexpected attribute"));
            }
        }
        let [
            Some(image),
            Some(block),
            Some(count),
            Some(mapped),
            Some(algorithm),
            Some(checksum),
            Some(map),
        ] = fields
        else {
            return Err(invalid("missing required field"));
        };
        if scalar(algorithm)? != "sha256" || number(scalar(image)?)? != size {
            return Err(invalid("unsupported checksum type or image size mismatch"));
        }
        let block = number(scalar(block)?)?;
        let blocks = number(scalar(count)?)?;
        if block == 0 || blocks != size.div_ceil(block) {
            return Err(invalid("invalid block geometry"));
        }
        let expected = hash(scalar(checksum)?)?;
        let element = checksum.range();
        let raw = &xml[element.clone()];
        let start = raw
            .find('>')
            .ok_or_else(|| invalid("invalid checksum element"))?
            + 1;
        let end = raw
            .rfind('<')
            .ok_or_else(|| invalid("invalid checksum element"))?;
        let value = raw
            .get(start..end)
            .ok_or_else(|| invalid("invalid checksum element"))?;
        let trimmed = value.trim();
        if trimmed != scalar(checksum)? {
            return Err(invalid("checksum must be literal ASCII"));
        }
        let pos = element.start + start + value.len() - value.trim_start().len();
        let mut digest = Sha256::new();
        digest.update(&bytes[..pos]);
        digest.update([b'0'; 64]);
        digest.update(&bytes[pos + 64..]);
        if Hash::from(digest.finalize()) != expected {
            return Err(Error(3, "bmap checksum mismatch".into()));
        }

        let mut ranges = Vec::new();
        let mut next = 0;
        let mut total = 0u64;
        for n in map.children() {
            if n.is_text() && !n.text().unwrap_or("").trim().is_empty() {
                return Err(invalid("unexpected BlockMap text"));
            }
            if !n.is_element() {
                continue;
            }
            if !named(n, "Range") || n.attributes().len() != 1 {
                return Err(invalid("unexpected Range structure"));
            }
            let v = scalar(n)?;
            let (a, b) = v.split_once('-').unwrap_or((v, v));
            let (a, b) = (number(a)?, number(b)?);
            if a < next || b < a || b >= blocks {
                return Err(invalid("unordered, overlapping or out-of-bounds range"));
            }
            next = b + 1;
            total = total
                .checked_add(next - a)
                .ok_or_else(|| invalid("mapped block overflow"))?;
            let offset = a
                .checked_mul(block)
                .ok_or_else(|| invalid("offset overflow"))?;
            let end = if next == blocks {
                size
            } else {
                next.checked_mul(block)
                    .ok_or_else(|| invalid("end overflow"))?
            };
            ranges.push(Range {
                offset,
                len: end - offset,
                hash: Some(hash(
                    n.attribute("chksum")
                        .ok_or_else(|| invalid("missing range checksum"))?,
                )?),
            });
        }
        if total != number(scalar(mapped)?)? {
            return Err(invalid("mapped block count mismatch"));
        }
        Ok(Self { size, ranges })
    }
    pub fn stats(&self) -> (u64, u64, usize) {
        (
            self.size,
            self.ranges.iter().map(|r| r.len).sum(),
            self.ranges.len(),
        )
    }
    pub fn spans(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.ranges.iter().map(|r| (r.offset, r.len))
    }
    /// Hashes every range and returns the indices whose SHA-256 differs from
    /// the bmap (all of them, not just the first). I/O errors still abort.
    pub fn check_all(
        &self,
        image: &mut (impl Read + Seek),
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<Vec<usize>> {
        let mut buf = vec![0; 4 << 20];
        let mut bad = Vec::new();
        for (i, r) in self.ranges.iter().enumerate() {
            let got = scan(image, r, &mut buf, |b| progress(b.len() as u64))?;
            if r.hash.is_some_and(|h| h != got) {
                bad.push(i);
            }
        }
        Ok(bad)
    }
    pub fn preflight(&self, image: &mut (impl Read + Seek)) -> Result<Validated<'_>> {
        self.preflight_with(image, |_| Ok(()))
    }
    pub fn preflight_with(
        &self,
        image: &mut (impl Read + Seek),
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<Validated<'_>> {
        let mut buf = vec![0; 4 << 20];
        let mut hashes = Vec::new();
        for r in &self.ranges {
            let got = scan(image, r, &mut buf, |b| progress(b.len() as u64))?;
            if r.hash.is_some_and(|h| h != got) {
                return Err(mismatch(3, r));
            }
            hashes.push(got);
        }
        Ok(Validated {
            plan: self,
            hashes,
            buf,
        })
    }
}
pub struct Validated<'a> {
    plan: &'a Plan,
    hashes: Vec<Hash>,
    buf: Vec<u8>,
}
impl Validated<'_> {
    pub fn copy(
        &mut self,
        image: &mut (impl Read + Seek),
        out: &mut (impl Write + Seek),
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        self.copy_with(image, out, |n| {
            progress(n);
            Ok(())
        })
    }
    pub fn copy_with(
        &mut self,
        image: &mut (impl Read + Seek),
        out: &mut (impl Write + Seek),
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        for (r, h) in self.plan.ranges.iter().zip(&self.hashes) {
            out.seek(SeekFrom::Start(r.offset))?;
            let got = scan(image, r, &mut self.buf, |b| {
                out.write_all(b)?;
                progress(b.len() as u64)
            })?;
            if &got != h {
                return Err(mismatch(3, r));
            }
        }
        Ok(())
    }
    pub fn verify(
        &mut self,
        out: &mut (impl Read + Seek),
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        self.verify_with(out, |n| {
            progress(n);
            Ok(())
        })
    }
    pub fn verify_with(
        &mut self,
        out: &mut (impl Read + Seek),
        mut progress: impl FnMut(u64) -> Result<()>,
    ) -> Result<()> {
        for (r, h) in self.plan.ranges.iter().zip(&self.hashes) {
            if scan(out, r, &mut self.buf, |b| progress(b.len() as u64))? != *h {
                return Err(mismatch(6, r));
            }
        }
        Ok(())
    }
}
fn mismatch(code: i32, r: &Range) -> Error {
    Error(
        code,
        format!(
            "{} checksum mismatch at byte {}",
            if code == 6 { "readback" } else { "image" },
            r.offset
        ),
    )
}
fn scan(
    input: &mut (impl Read + Seek),
    r: &Range,
    buf: &mut [u8],
    mut consume: impl FnMut(&[u8]) -> Result<()>,
) -> Result<Hash> {
    input.seek(SeekFrom::Start(r.offset))?;
    let mut left = r.len;
    let mut hash = Sha256::new();
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        input.read_exact(&mut buf[..n])?;
        hash.update(&buf[..n]);
        consume(&buf[..n])?;
        left -= n as u64;
    }
    Ok(hash.finalize().into())
}
