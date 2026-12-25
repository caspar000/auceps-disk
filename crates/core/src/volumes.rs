//! Drives and their free space.

use std::ffi::{CStr, CString, c_void};

use objc2_foundation::{
    NSNumber, NSString, NSURL, NSURLVolumeAvailableCapacityForImportantUsageKey,
};
use serde::Serialize;

use crate::tree::DATA_VOLUME;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    pub name: String,
    /// What to pass to the scanner.
    pub path: String,
    pub total: u64,
    pub free: u64,
    /// Space macOS frees by itself when it runs low.
    pub purgeable: u64,
    /// Used by this volume alone. Other volumes can share the same drive.
    pub used: u64,
    pub startup: bool,
    pub read_only: bool,
    pub format: String,
}

struct Mount {
    on: String,
    format: String,
    flags: u32,
    total: u64,
    free: u64,
}

fn text(chars: &[libc::c_char]) -> String {
    unsafe { CStr::from_ptr(chars.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

fn mounts() -> Vec<Mount> {
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    let mut list: Vec<libc::statfs> = Vec::with_capacity(count.max(0) as usize + 4);
    let bytes = (list.capacity() * std::mem::size_of::<libc::statfs>()) as i32;
    let count = unsafe { libc::getfsstat(list.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    unsafe { list.set_len(count.max(0) as usize) };
    list.iter()
        .map(|m| Mount {
            on: text(&m.f_mntonname),
            format: text(&m.f_fstypename),
            flags: m.f_flags,
            total: m.f_blocks * m.f_bsize as u64,
            free: m.f_bavail * m.f_bsize as u64,
        })
        .collect()
}

/// Whether another drive is mounted at `path` or inside it.
pub fn holds_mount(path: &str) -> bool {
    let inside = format!("{}/", path.trim_end_matches('/'));
    mounts()
        .iter()
        .any(|m| m.on == path || m.on.starts_with(&inside))
}

fn space_used(path: &str) -> Option<u64> {
    const ATTR_VOL_INFO: u32 = 0x8000_0000;
    const ATTR_VOL_SPACEUSED: u32 = 0x0080_0000;
    let mut list: libc::attrlist = unsafe { std::mem::zeroed() };
    list.bitmapcount = 5;
    list.volattr = ATTR_VOL_INFO | ATTR_VOL_SPACEUSED;
    let c = CString::new(path).ok()?;
    let mut buf = [0u8; 12];
    let ok = unsafe {
        libc::getattrlist(
            c.as_ptr(),
            (&raw mut list).cast::<c_void>(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            0,
        )
    };
    (ok == 0).then(|| u64::from_ne_bytes(buf[4..12].try_into().unwrap()))
}

fn purgeable(path: &str, free: u64) -> u64 {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let mut value = None;
    let available = unsafe {
        url.getResourceValue_forKey_error(
            &mut value,
            NSURLVolumeAvailableCapacityForImportantUsageKey,
        )
        .ok()
        .and_then(|()| value?.downcast::<NSNumber>().ok())
        .map_or(0, |n| n.as_u64())
    };
    available.saturating_sub(free)
}

pub fn list() -> Vec<Volume> {
    let mut out: Vec<Volume> = mounts()
        .into_iter()
        .filter(|m| {
            m.on == DATA_VOLUME
                || (m.on.starts_with("/Volumes/")
                    && m.flags & (libc::MNT_DONTBROWSE as u32) == 0
                    && m.flags & (libc::MNT_LOCAL as u32) != 0)
        })
        .map(|m| {
            let startup = m.on == DATA_VOLUME;
            let name = if startup {
                startup_name()
            } else {
                m.on["/Volumes/".len()..].to_string()
            };
            Volume {
                name,
                used: space_used(&m.on).unwrap_or(m.total - m.free),
                purgeable: if startup { purgeable("/", m.free) } else { 0 },
                total: m.total,
                free: m.free,
                startup,
                read_only: m.flags & (libc::MNT_RDONLY as u32) != 0,
                format: m.format,
                path: m.on,
            }
        })
        .collect();
    out.sort_by_key(|v| !v.startup);
    out
}

fn startup_name() -> String {
    // The startup disk appears in /Volumes as a link to `/`.
    std::fs::read_dir("/Volumes")
        .into_iter()
        .flatten()
        .flatten()
        .find(|e| std::fs::read_link(e.path()).is_ok_and(|t| t.as_os_str() == "/"))
        .map_or("Macintosh HD".into(), |e| {
            e.file_name().to_string_lossy().into_owned()
        })
}

pub fn free_space(path: &str) -> u64 {
    let Ok(c) = CString::new(path) else { return 0 };
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    match unsafe { libc::statfs(c.as_ptr(), &mut s) } {
        0 => s.f_bavail * s.f_bsize as u64,
        _ => 0,
    }
}
