//! Sector-aligned I/O adapter for raw disk handles.
//!
//! Windows raw disk handles accept only sector-aligned offsets and lengths.
//! Writes are buffered to whole sectors; a partial final sector is padded with
//! zeros by `finish` or the next seek. Reads fetch the enclosing aligned span.
use std::io::{self, Read, Seek, SeekFrom, Write};

pub struct Aligned<F> {
    inner: F,
    sector: u64,
    pos: u64,
    tail: Vec<u8>,
    scratch: Vec<u8>,
}

impl<F: Read + Write + Seek> Aligned<F> {
    pub fn new(inner: F, sector: u64) -> io::Result<Self> {
        if !sector.is_power_of_two() || sector < 512 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid sector size",
            ));
        }
        Ok(Self {
            inner,
            sector,
            pos: 0,
            tail: Vec::new(),
            scratch: Vec::new(),
        })
    }
    /// Pads and writes a pending partial sector.
    pub fn finish(&mut self) -> io::Result<()> {
        if !self.tail.is_empty() {
            self.tail.resize(self.sector as usize, 0);
            self.inner.write_all(&self.tail)?;
            self.tail.clear();
        }
        Ok(())
    }
    pub fn get_mut(&mut self) -> &mut F {
        &mut self.inner
    }
}

impl<F: Read + Write + Seek> Write for Aligned<F> {
    fn write(&mut self, mut buf: &[u8]) -> io::Result<usize> {
        let n = buf.len();
        let s = self.sector as usize;
        if self.tail.is_empty() && !self.pos.is_multiple_of(self.sector) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unaligned disk write",
            ));
        }
        if !self.tail.is_empty() {
            let take = (s - self.tail.len()).min(buf.len());
            self.tail.extend_from_slice(&buf[..take]);
            buf = &buf[take..];
            if self.tail.len() == s {
                self.inner.write_all(&self.tail)?;
                self.tail.clear();
            }
        }
        let whole = buf.len() / s * s;
        if whole > 0 {
            self.inner.write_all(&buf[..whole])?;
        }
        self.tail.extend_from_slice(&buf[whole..]);
        self.pos += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<F: Read + Write + Seek> Seek for Aligned<F> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.finish()?;
        self.pos = match to {
            SeekFrom::Start(p) => p,
            SeekFrom::Current(d) => self
                .pos
                .checked_add_signed(d)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad seek"))?,
            SeekFrom::End(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "seek from end unsupported",
                ));
            }
        };
        self.inner
            .seek(SeekFrom::Start(self.pos / self.sector * self.sector))?;
        Ok(self.pos)
    }
}

impl<F: Read + Write + Seek> Read for Aligned<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.finish()?;
        let want = buf.len().min(4 << 20);
        let start = self.pos / self.sector * self.sector;
        let skip = (self.pos - start) as usize;
        let len = (skip + want).div_ceil(self.sector as usize) * self.sector as usize;
        self.scratch.resize(len, 0);
        self.inner.seek(SeekFrom::Start(start))?;
        self.inner.read_exact(&mut self.scratch[..len])?;
        buf[..want].copy_from_slice(&self.scratch[skip..skip + want]);
        self.pos += want as u64;
        Ok(want)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Rejects any unaligned access, like a raw disk handle.
    struct Strict(Cursor<Vec<u8>>);
    impl Read for Strict {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            assert!(b.len().is_multiple_of(512) && self.0.position().is_multiple_of(512));
            self.0.read(b)
        }
    }
    impl Write for Strict {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            assert!(b.len().is_multiple_of(512) && self.0.position().is_multiple_of(512));
            self.0.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Strict {
        fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
            self.0.seek(p)
        }
    }

    #[test]
    fn pads_tail_and_reads_unaligned() {
        let mut a = Aligned::new(Strict(Cursor::new(vec![0xAA; 4096])), 512).unwrap();
        a.seek(SeekFrom::Start(512)).unwrap();
        a.write_all(&[1; 300]).unwrap();
        a.write_all(&[2; 600]).unwrap();
        a.finish().unwrap();
        let disk = a.get_mut().0.get_ref().clone();
        assert_eq!(&disk[512..812], &[1; 300]);
        assert_eq!(&disk[812..1412], &[2; 600]);
        assert!(disk[1412..1536].iter().all(|&b| b == 0));
        assert!(disk[1536..].iter().all(|&b| b == 0xAA));
        a.seek(SeekFrom::Start(700)).unwrap();
        let mut got = [0; 200];
        a.read_exact(&mut got).unwrap();
        assert_eq!(&got[..112], &[1; 112]);
        assert_eq!(&got[112..], &[2; 88]);
    }

    #[test]
    fn rejects_unaligned_write_start() {
        let mut a = Aligned::new(Strict(Cursor::new(vec![0; 1024])), 512).unwrap();
        a.seek(SeekFrom::Start(10)).unwrap();
        assert!(a.write(&[1]).is_err());
    }
}
