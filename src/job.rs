//! Write pipeline shared by the CLI and the GUI.
use crate::{Error, MAX_XML, Plan, Result, disks::Disk};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

pub enum Target {
    /// New local file (never overwrites).
    File(PathBuf),
    /// Physical disk; the snapshot is re-checked before and after locking.
    Disk(Disk),
}

pub struct Request {
    pub image: PathBuf,
    pub bmap: Option<PathBuf>,
    pub nobmap: bool,
    pub target: Target,
    pub dry_run: bool,
    pub readback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

pub enum Event {
    Phase {
        name: &'static str,
        total: u64,
    },
    Advance(u64),
    Log(Level, String),
    /// Dry-run: every range matched the bmap (number of ranges).
    Consistent(usize),
    /// Dry-run: image ranges whose SHA-256 differs from the bmap.
    Mismatch(Vec<(u64, u64)>),
}

pub const CANCELLED: i32 = 130;

fn suffix(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(ext);
    s.into()
}
fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
pub fn local(path: &Path) -> Result<PathBuf> {
    let p = std::path::absolute(path)?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)))
            || p.components().skip(1).any(|c| match c {
                Component::Normal(s) => {
                    let s = s.to_string_lossy();
                    let stem = s
                        .split('.')
                        .next()
                        .unwrap_or("")
                        .trim_end()
                        .to_ascii_uppercase();
                    s.contains(':')
                        || s.ends_with([' ', '.'])
                        || matches!(
                            stem.as_str(),
                            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                        )
                        || (stem.starts_with("COM") || stem.starts_with("LPT"))
                            && stem[3..].chars().count() == 1
                }
                _ => false,
            })
        {
            return Err(Error(4, "only ordinary file paths are supported".into()));
        }
    }
    Ok(p)
}
fn input(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1); // FILE_SHARE_READ only
    }
    if !path.metadata()?.is_file() {
        return Err(Error(2, "input must be a regular file".into()));
    }
    let f = opts.open(path)?;
    if !f.metadata()?.is_file() {
        return Err(Error(2, "input must be a regular file".into()));
    }
    Ok(f)
}
fn reject_signatures(path: &Path) -> Result<()> {
    for ext in [".asc", ".sig", ".gpg", ".p7s"] {
        if exists(&suffix(path, ext))? {
            return Err(Error(2, "detached signatures are not supported".into()));
        }
    }
    Ok(())
}

/// What the GUI map view needs: validated bmap ranges and the image's
/// partition table. Image data checksums are not read here (that happens in
/// the dry-run / write preflight).
pub struct MapInfo {
    pub image_size: u64,
    pub mapped: u64,
    pub spans: Vec<(u64, u64)>,
    pub bmap: Option<PathBuf>,
    pub table: crate::layout::Table,
    pub parts: Vec<crate::layout::Part>,
    /// False for a bmap-only preview (no partition information).
    pub has_image: bool,
}

/// Map preview from a bmap alone, using its declared image size.
pub fn load_bmap_only(bmap: &Path) -> Result<MapInfo> {
    let path = local(bmap)?;
    let mut bytes = Vec::new();
    input(&path)?
        .take(MAX_XML as u64 + 1)
        .read_to_end(&mut bytes)?;
    let size = crate::bmap_image_size(&bytes)?;
    let plan = Plan::parse(&bytes, size)?;
    let (_, mapped, _) = plan.stats();
    Ok(MapInfo {
        image_size: size,
        mapped,
        spans: plan.spans().collect(),
        bmap: Some(path),
        table: crate::layout::Table::None,
        parts: vec![],
        has_image: false,
    })
}

/// Image path implied by a bmap name (`x.wic.bmap` -> `x.wic`), if it exists.
pub fn image_for_bmap(bmap: &Path) -> Option<PathBuf> {
    let s = bmap.to_str()?;
    let base = s
        .strip_suffix(".bmap")
        .or_else(|| s.strip_suffix(".BMAP"))?;
    let p = PathBuf::from(base);
    p.is_file().then_some(p)
}

fn reject_compressed(src: &mut File, size: u64) -> Result<()> {
    let mut header = [0u8; 6];
    let n = size.min(6) as usize;
    src.read_exact(&mut header[..n])?;
    src.seek(SeekFrom::Start(0))?;
    if [
        b"\x1f\x8b".as_slice(),
        b"\xfd7zXZ\0",
        b"\x28\xb5\x2f\xfd",
        b"PK\x03\x04",
        b"BZh",
        b"-----B",
    ]
    .iter()
    .any(|magic| header[..n].starts_with(magic))
    {
        return Err(Error(
            2,
            "圧縮・アーマー形式の入力は未対応（展開してから指定）".into(),
        ));
    }
    Ok(())
}

fn load_plan(
    image: &Path,
    bmap: Option<&Path>,
    nobmap: bool,
    size: u64,
) -> Result<(Plan, Option<PathBuf>)> {
    if nobmap {
        return Ok((Plan::full(size)?, None));
    }
    let path = match bmap {
        Some(p) => local(p)?,
        None => suffix(image, ".bmap"),
    };
    reject_signatures(&path)?;
    let mut bytes = Vec::new();
    input(&path)?
        .take(MAX_XML as u64 + 1)
        .read_to_end(&mut bytes)?;
    if let Ok(declared) = crate::bmap_image_size(&bytes)
        && declared != size
    {
        return Err(Error(
            3,
            format!(
                "イメージサイズが bmap と一致しない（bmap: {declared} bytes / イメージ: {size} bytes）。別ビルドの組み合わせか、展開前の圧縮ファイルでは？"
            ),
        ));
    }
    let plan = Plan::parse(&bytes, size).map_err(|Error(c, m)| {
        if m == "bmap checksum mismatch" {
            Error(
                c,
                "bmap ファイル自体のチェックサムが合わない（bmap が編集・破損されている）".into(),
            )
        } else {
            Error(c, format!("bmap が不正: {m}"))
        }
    })?;
    Ok((plan, Some(path)))
}

pub fn load_map(image: &Path, bmap: Option<&Path>, nobmap: bool) -> Result<MapInfo> {
    let image = local(image)?;
    let mut src = input(&image)?;
    let size = src.metadata()?.len();
    reject_compressed(&mut src, size)?;
    let (plan, bmap) = load_plan(&image, bmap, nobmap, size)?;
    let (table, parts) = crate::layout::read(&mut src, size);
    let (_, mapped, _) = plan.stats();
    Ok(MapInfo {
        image_size: size,
        mapped,
        spans: plan.spans().collect(),
        bmap,
        table,
        parts,
        has_image: true,
    })
}

/// Default bmap path for an image, if one exists next to it.
pub fn default_bmap(image: &Path) -> Option<PathBuf> {
    let p = suffix(image, ".bmap");
    p.is_file().then_some(p)
}

fn summary(label: &str, bytes: u64, start: Instant) -> String {
    let seconds = start.elapsed().as_secs_f64();
    format!(
        "{label}: {bytes} bytes in {seconds:.2}s ({:.2} MiB/s)",
        bytes as f64 / seconds.max(0.000001) / 1048576.0
    )
}

pub fn run(req: &Request, cancel: &AtomicBool, mut on: impl FnMut(Event)) -> Result<()> {
    let image = local(&req.image)?;
    if let Target::File(dest) = &req.target
        && exists(&local(dest)?)?
    {
        return Err(Error(4, "destination already exists".into()));
    }
    reject_signatures(&image)?;
    let mut src = input(&image)?;
    let size = src.metadata()?.len();
    reject_compressed(&mut src, size)?;
    let (plan, used) = load_plan(&image, req.bmap.as_deref(), req.nobmap, size)?;
    if let Some(p) = used {
        on(Event::Log(Level::Info, format!("bmap: {}", p.display())));
    }
    let (size, mapped, ranges) = plan.stats();
    on(Event::Log(
        Level::Info,
        format!(
            "image={size} mapped={mapped} skipped={} ranges={ranges}",
            size - mapped
        ),
    ));

    let check = |on: &mut dyn FnMut(Event), n: u64| -> Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error(CANCELLED, "キャンセルされました".into()));
        }
        on(Event::Advance(n));
        Ok(())
    };

    if let Target::Disk(expected) = &req.target {
        preflight_disk(expected, &plan)?;
        on(Event::Log(Level::Info, expected.line()));
    }

    let start = Instant::now();
    on(Event::Phase {
        name: "イメージ検証",
        total: mapped,
    });
    if req.dry_run {
        // Scan everything so the user sees every inconsistent range at once.
        let bad = plan.check_all(&mut src, |n| check(&mut on, n))?;
        if !bad.is_empty() {
            let spans: Vec<_> = plan
                .spans()
                .enumerate()
                .filter(|(i, _)| bad.binary_search(i).is_ok())
                .map(|(_, s)| s)
                .collect();
            for (a, l) in spans.iter().take(20) {
                on(Event::Log(
                    Level::Error,
                    format!("不一致: offset=0x{a:X} bytes={l}"),
                ));
            }
            on(Event::Mismatch(spans));
            return Err(Error(
                3,
                format!(
                    "wic と bmap が不整合: {} / {ranges} 範囲で SHA-256 不一致",
                    bad.len()
                ),
            ));
        }
        if !req.nobmap {
            on(Event::Consistent(ranges));
        }
        on(Event::Log(
            Level::Ok,
            summary("image verified", mapped, start),
        ));
        on(Event::Log(
            Level::Info,
            "dry-run: 書き込みなしで終了".into(),
        ));
        return Ok(());
    }
    let mut checked = plan.preflight_with(&mut src, |n| check(&mut on, n))?;
    on(Event::Log(
        Level::Ok,
        summary("image verified", mapped, start),
    ));

    match &req.target {
        Target::File(dest) => {
            let dest = local(dest)?;
            let mut opts = OpenOptions::new();
            opts.read(true).write(true).create_new(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                opts.share_mode(0);
            }
            let mut out = opts.open(&dest)?;
            let result: Result<()> = (|| {
                out.set_len(size)?;
                let t = Instant::now();
                on(Event::Phase {
                    name: "書き込み",
                    total: mapped,
                });
                checked.copy_with(&mut src, &mut out, |n| check(&mut on, n))?;
                out.sync_all()?;
                on(Event::Log(Level::Ok, summary("written", mapped, t)));
                if req.readback {
                    let t = Instant::now();
                    on(Event::Phase {
                        name: "読み戻し検証",
                        total: mapped,
                    });
                    checked.verify_with(&mut out, |n| check(&mut on, n))?;
                    on(Event::Log(Level::Ok, summary("verified", mapped, t)));
                }
                Ok(())
            })();
            if result.is_err() {
                let _ = out.sync_all();
                on(Event::Log(
                    Level::Warn,
                    format!("出力が不完全な可能性: {}", dest.display()),
                ));
            }
            result?;
        }
        Target::Disk(expected) => {
            #[cfg(windows)]
            write_disk(
                expected,
                size,
                mapped,
                &mut src,
                &mut checked,
                req.readback,
                &mut |e| on(e),
                &check,
            )?;
            #[cfg(not(windows))]
            {
                let _ = (expected, &mut checked);
                return Err(Error(4, "physical disks require Windows".into()));
            }
        }
    }
    on(Event::Log(
        Level::Ok,
        format!("完了 total {:.2}s", start.elapsed().as_secs_f64()),
    ));
    Ok(())
}

/// Re-reads the disk inventory and checks identity, protection, capacity and
/// sector alignment of every mapped range.
fn preflight_disk(expected: &Disk, plan: &Plan) -> Result<Disk> {
    let now = crate::disks::find(expected.number)?;
    if !now.same_as(expected) {
        return Err(Error(
            4,
            "ディスクが選択時と一致しません（差し替え？）。一覧を更新してください".into(),
        ));
    }
    if let Some(why) = now.blocked() {
        return Err(Error(4, format!("書き込み対象外: {why}")));
    }
    let (size, _, _) = plan.stats();
    if now.size < size {
        return Err(Error(4, "ディスク容量がイメージより小さい".into()));
    }
    let sector = u64::from(now.logical_sector_size);
    if plan
        .spans()
        .any(|(a, len)| a % sector != 0 || (len % sector != 0 && a + len != size))
    {
        return Err(Error(4, "セクタ境界に揃わない bmap".into()));
    }
    Ok(now)
}

#[cfg(windows)]
type Check<'a> = dyn Fn(&mut dyn FnMut(Event), u64) -> Result<()> + 'a;
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn write_disk(
    expected: &Disk,
    size: u64,
    mapped: u64,
    src: &mut File,
    checked: &mut crate::Validated<'_>,
    readback: bool,
    on: &mut dyn FnMut(Event),
    check: &Check,
) -> Result<()> {
    use crate::{aligned::Aligned, disks, physical};
    use std::io::Write;
    let sector = u64::from(expected.logical_sector_size);
    let ex = physical::open(expected, |m| on(Event::Log(Level::Info, m)))?;
    // Identity again, now that the volumes are locked.
    let now = disks::find(expected.number)?;
    if !now.same_as(expected) {
        return Err(Error(4, "ロック後のディスク照合に失敗".into()));
    }
    let result: Result<()> = (|| {
        let mut out = Aligned::new(&ex.disk, sector)?;
        let t = Instant::now();
        on(Event::Phase {
            name: "書き込み",
            total: mapped,
        });
        checked.copy_with(src, &mut out, |n| check(on, n))?;
        out.finish()?;
        // Stale backup GPT at the end of a larger card confuses partitioners;
        // zero the last MiB when it lies beyond the image.
        let end = size.div_ceil(sector) * sector;
        let wipe = (1u64 << 20).min(expected.size.saturating_sub(end)) / sector * sector;
        if wipe > 0 {
            out.seek(SeekFrom::Start(expected.size - wipe))?;
            out.write_all(&vec![0; wipe as usize])?;
            out.finish()?;
            on(Event::Log(
                Level::Info,
                format!("末尾 {wipe} bytes をゼロクリア（旧バックアップ GPT）"),
            ));
        }
        out.flush()?;
        ex.disk.sync_all()?;
        on(Event::Log(Level::Ok, summary("written", mapped, t)));
        if readback {
            let t = Instant::now();
            on(Event::Phase {
                name: "読み戻し検証",
                total: mapped,
            });
            checked.verify_with(&mut out, |n| check(on, n))?;
            on(Event::Log(Level::Ok, summary("verified", mapped, t)));
        }
        Ok(())
    })();
    if result.is_err() {
        on(Event::Log(
            Level::Warn,
            "ディスクの内容は不完全な可能性があります".into(),
        ));
    }
    ex.update_properties();
    drop(ex);
    disks::rescan(expected.number);
    result
}
