//! Windows disk inventory via the Storage management CIM provider.
use crate::{Error, Result};
use serde::Deserialize;

pub fn number(path: &std::path::Path) -> Option<u32> {
    let s = path.to_str()?.to_ascii_lowercase();
    let n = s.strip_prefix(r"\\.\physicaldrive")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct Disk {
    pub number: u32,
    pub friendly_name: Option<String>,
    pub size: u64,
    pub bus_type: u16,
    pub logical_sector_size: u32,
    pub physical_sector_size: u32,
    pub number_of_partitions: u32,
    pub is_boot: bool,
    pub is_system: bool,
    pub boot_from_disk: bool,
    pub is_clustered: bool,
    pub is_offline: bool,
    pub is_read_only: bool,
    pub unique_id: Option<String>,
}

impl Disk {
    /// Reason the disk must not be written, or `None` when it is an eligible
    /// removable USB/SD target.
    pub fn blocked(&self) -> Option<&'static str> {
        if self.is_boot || self.is_system || self.boot_from_disk || self.is_clustered {
            Some("システム/ブート/クラスタ ディスク")
        } else if !matches!(self.bus_type, 7 | 12) {
            Some("USB/SD 以外")
        } else if self.is_read_only {
            Some("読み取り専用")
        } else if self.is_offline {
            Some("オフライン")
        } else if self
            .unique_id
            .as_ref()
            .is_none_or(|id| id.trim().is_empty())
        {
            Some("識別子なし")
        } else if !matches!(self.logical_sector_size, 512 | 4096) {
            Some("未対応のセクタサイズ")
        } else {
            None
        }
    }
    pub fn bus(&self) -> &'static str {
        match self.bus_type {
            7 => "USB",
            12 => "SD",
            17 => "NVMe",
            11 => "SATA",
            15 => "VHD",
            _ => "other",
        }
    }
    pub fn path(&self) -> String {
        format!(r"\\.\PhysicalDrive{}", self.number)
    }
    pub fn name(&self) -> &str {
        self.friendly_name.as_deref().unwrap_or("unknown")
    }
    /// Same physical medium as `other` (guards against card swaps).
    pub fn same_as(&self, other: &Disk) -> bool {
        self.number == other.number && self.unique_id == other.unique_id && self.size == other.size
    }
    pub fn line(&self) -> String {
        format!(
            "{} model={:?} size={} bus={} logical={} physical={} partitions={} status={}",
            self.path(),
            self.name(),
            self.size,
            self.bus(),
            self.logical_sector_size,
            self.physical_sector_size,
            self.number_of_partitions,
            self.blocked().unwrap_or("書き込み可能")
        )
    }
}

#[cfg(windows)]
pub(crate) fn powershell(script: &str) -> Result<Vec<u8>> {
    use std::os::windows::process::CommandExt;
    let root =
        std::env::var_os("SystemRoot").ok_or_else(|| Error(4, "SystemRoot unavailable".into()))?;
    let exe =
        std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = format!(
        "$ErrorActionPreference='Stop'\n[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)\n{script}"
    );
    let out = std::process::Command::new(exe)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|e| Error(4, e.to_string()))?;
    if !out.status.success() {
        return Err(Error(
            4,
            format!(
                "PowerShell failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    Ok(out.stdout)
}

pub fn inventory() -> Result<Vec<Disk>> {
    #[cfg(windows)]
    {
        let out = powershell(
            "$d=@(Get-CimInstance -Namespace root/Microsoft/Windows/Storage -ClassName MSFT_Disk | Select-Object Number,FriendlyName,Size,BusType,LogicalSectorSize,PhysicalSectorSize,NumberOfPartitions,IsBoot,IsSystem,BootFromDisk,IsClustered,IsOffline,IsReadOnly,UniqueId)\nConvertTo-Json -InputObject $d -Compress",
        )?;
        let mut disks: Vec<Disk> = serde_json::from_slice(&out)
            .map_err(|e| Error(4, format!("incomplete Windows Storage inventory: {e}")))?;
        disks.sort_by_key(|d| d.number);
        Ok(disks)
    }
    #[cfg(not(windows))]
    Err(Error(4, "disk inventory requires Windows".into()))
}

pub fn find(number: u32) -> Result<Disk> {
    let mut hits = inventory()?.into_iter().filter(|d| d.number == number);
    let disk = hits
        .next()
        .ok_or_else(|| Error(4, "disk not found".into()))?;
    if hits.next().is_some() {
        return Err(Error(4, "ambiguous disk number".into()));
    }
    Ok(disk)
}

/// Volume GUID paths (`\\?\Volume{..}`) of partitions on the disk, without the
/// trailing backslash so they open as volume devices.
#[cfg(windows)]
pub(crate) fn volumes(number: u32) -> Result<Vec<String>> {
    let out = powershell(&format!(
        "$v=@(Get-Partition -DiskNumber {number} -ErrorAction SilentlyContinue | ForEach-Object {{ $_.AccessPaths }} | Where-Object {{ $_ -like '\\\\?\\Volume*' }} | Sort-Object -Unique)\nConvertTo-Json -InputObject $v -Compress"
    ))?;
    let v: Vec<String> = serde_json::from_slice(&out)
        .map_err(|e| Error(4, format!("volume enumeration failed: {e}")))?;
    Ok(v.into_iter()
        .map(|p| p.trim_end_matches('\\').to_owned())
        .collect())
}

/// Partition as Windows currently sees it (for the before/after preview).
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct DiskPart {
    pub number: u32,
    pub offset: u64,
    pub size: u64,
    pub kind: String,
    pub letter: String,
    pub label: String,
    pub fs: String,
}

pub fn partitions(number: u32) -> Result<Vec<DiskPart>> {
    #[cfg(windows)]
    {
        let out = powershell(&format!(
            r#"$p=@(Get-Partition -DiskNumber {number} -ErrorAction SilentlyContinue | ForEach-Object {{
  $v = $_ | Get-Volume -ErrorAction SilentlyContinue
  $l = if ($_.DriveLetter -and [int][char]$_.DriveLetter -ne 0) {{ "$($_.DriveLetter):" }} else {{ "" }}
  [pscustomobject]@{{ Number=[uint32]$_.PartitionNumber; Offset=[uint64]$_.Offset; Size=[uint64]$_.Size; Kind="$($_.Type)"; Letter=$l; Label="$($v.FileSystemLabel)"; Fs="$($v.FileSystem)" }}
}})
ConvertTo-Json -InputObject $p -Compress"#
        ))?;
        serde_json::from_slice(&out).map_err(|e| Error(4, format!("partition query failed: {e}")))
    }
    #[cfg(not(windows))]
    {
        let _ = number;
        Err(Error(4, "requires Windows".into()))
    }
}

pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        powershell("([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)")
            .map(|o| String::from_utf8_lossy(&o).trim().eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    false
}

/// Asks Windows to re-read the partition table after writing.
#[cfg(windows)]
pub(crate) fn rescan(number: u32) {
    let _ = powershell(&format!("Update-Disk -Number {number}"));
}
