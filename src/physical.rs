//! Exclusive raw access to a physical disk on Windows.
//!
//! Every volume on the disk is locked and dismounted, and the lock handles are
//! held until the write finishes, so Windows cannot remount or touch the
//! filesystem while raw sectors change.
#![allow(unsafe_code)]
use crate::{Error, Result, disks};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn DeviceIoControl(
        device: *mut c_void,
        code: u32,
        in_buf: *const c_void,
        in_size: u32,
        out_buf: *mut c_void,
        out_size: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

const FSCTL_LOCK_VOLUME: u32 = 0x0009_0018;
const FSCTL_DISMOUNT_VOLUME: u32 = 0x0009_0020;
const IOCTL_DISK_UPDATE_PROPERTIES: u32 = 0x0007_0140;
const FILE_SHARE_READ_WRITE: u32 = 3;
const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;

fn ioctl(f: &File, code: u32) -> io::Result<()> {
    let mut returned = 0u32;
    // SAFETY: `f` owns a valid handle for the duration of the call; the
    // control codes used here take no input or output buffers.
    let ok = unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            code,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn open_rw(path: &str, flags: u32) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(flags)
        .open(path)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::PermissionDenied {
                Error(4, format!("{path} を開けません（管理者権限が必要）"))
            } else {
                Error(5, format!("{path}: {e}"))
            }
        })
}

pub struct Exclusive {
    _volumes: Vec<File>,
    pub disk: File,
}

impl Exclusive {
    pub fn update_properties(&self) {
        let _ = ioctl(&self.disk, IOCTL_DISK_UPDATE_PROPERTIES);
    }
}

pub fn open(disk: &disks::Disk, mut log: impl FnMut(String)) -> Result<Exclusive> {
    let mut locked = Vec::new();
    for path in disks::volumes(disk.number)? {
        let v = open_rw(&path, 0)?;
        let mut tries = 0;
        loop {
            match ioctl(&v, FSCTL_LOCK_VOLUME) {
                Ok(()) => break,
                Err(e) if tries < 20 => {
                    tries += 1;
                    if tries == 1 {
                        log(format!("ボリュームのロック待ち: {path} ({e})"));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                Err(e) => {
                    return Err(Error(
                        4,
                        format!(
                            "{path} をロックできません。開いているファイルやエクスプローラーを閉じてください: {e}"
                        ),
                    ));
                }
            }
        }
        ioctl(&v, FSCTL_DISMOUNT_VOLUME)
            .map_err(|e| Error(4, format!("{path} をアンマウントできません: {e}")))?;
        log(format!("ロック・アンマウント済み: {path}"));
        locked.push(v);
    }
    let disk = open_rw(&disk.path(), FILE_FLAG_WRITE_THROUGH)?;
    Ok(Exclusive {
        _volumes: locked,
        disk,
    })
}
