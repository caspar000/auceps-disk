//! Multi-threaded folder scan built on `getattrlistbulk`.

use std::collections::HashMap;
use std::ffi::{CString, c_int, c_void};
use std::io;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

use crate::tree::{BuildInput, CloneRec, DirRec, FileRec, Tree, marker_for};

/// Files at least this large get their own entry. Smaller ones are summed per folder.
pub const BIG_FILE: u64 = 1 << 20;

const ATTR_BIT_MAP_COUNT: u16 = 5;
const CMN_RETURNED: u32 = 0x8000_0000;
const CMN_ERROR: u32 = 0x2000_0000;
const CMN_NAME: u32 = 0x0000_0001;
const CMN_OBJTYPE: u32 = 0x0000_0008;
const CMN_MODTIME: u32 = 0x0000_0400;
const CMN_FLAGS: u32 = 0x0004_0000;
const CMN_FILEID: u32 = 0x0200_0000;
const FILE_LINKCOUNT: u32 = 0x1;
const FILE_ALLOCSIZE: u32 = 0x4;
const NEXT_PRIVATESIZE: u32 = 0x8;
const NEXT_CLONEID: u32 = 0x100;
const NEXT_CLONE_REFCNT: u32 = 0x1000;
const FSOPT_ATTR_CMN_EXTENDED: u64 = 0x20;
const SF_DATALESS: u32 = 0x4000_0000;
const VREG: u32 = 1;
const VDIR: u32 = 2;

/// Keys for hard links share a table with clone IDs, so they get their own bit.
const HARD_LINK: u64 = 1 << 63;

#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    common: u32,
    vol: u32,
    dir: u32,
    file: u32,
    fork: u32,
}

unsafe extern "C" {
    fn getattrlistbulk(
        fd: c_int,
        list: *mut AttrList,
        buf: *mut c_void,
        size: usize,
        options: u64,
    ) -> c_int;
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScanError {
    pub path: String,
    pub code: i32,
}

struct Job {
    id: u32,
    path: String,
}

struct Queue {
    jobs: Vec<Job>,
    busy: usize,
}

struct Shared<'a> {
    queue: Mutex<Queue>,
    wake: Condvar,
    next_id: AtomicU32,
    dev: i32,
    links: Mutex<HashMap<u64, ()>>,
    progress: &'a Progress,
}

#[derive(Default)]
struct Local {
    dirs: Vec<DirRec>,
    files: Vec<FileRec>,
    clones: Vec<CloneRec>,
    errors: Vec<ScanError>,
}

struct Fd(RawFd);
impl Drop for Fd {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

fn open_dir(path: &str) -> io::Result<Fd> {
    let c = CString::new(path)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    match unsafe { libc::open(c.as_ptr(), flags) } {
        -1 => Err(io::Error::last_os_error()),
        fd => Ok(Fd(fd)),
    }
}

fn device(fd: &Fd) -> io::Result<i32> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    match unsafe { libc::fstat(fd.0, &mut st) } {
        0 => Ok(st.st_dev),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Reads packed attribute values, which are only guaranteed 4-byte alignment.
struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn u32(&mut self) -> u32 {
        let v = u32::from_ne_bytes(self.buf[self.at..self.at + 4].try_into().unwrap());
        self.at += 4;
        v
    }
    fn u64(&mut self) -> u64 {
        let v = u64::from_ne_bytes(self.buf[self.at..self.at + 8].try_into().unwrap());
        self.at += 8;
        v
    }
}

struct Entry {
    name: String,
    kind: u32,
    mtime: u32,
    flags: u32,
    file_id: u64,
    links: u32,
    alloc: u64,
    private: Option<u64>,
    clone_id: u64,
    clone_refs: u32,
    error: u32,
}

fn parse_entry(buf: &[u8]) -> Entry {
    let mut r = Reader { buf, at: 4 };
    let (common, _vol, _dir, file, fork) = (r.u32(), r.u32(), r.u32(), r.u32(), r.u32());
    let mut e = Entry {
        name: String::new(),
        kind: 0,
        mtime: 0,
        flags: 0,
        file_id: 0,
        links: 1,
        alloc: 0,
        private: None,
        clone_id: 0,
        clone_refs: 0,
        error: 0,
    };
    if common & CMN_ERROR != 0 {
        e.error = r.u32();
    }
    if common & CMN_NAME != 0 {
        let base = r.at;
        let offset = r.u32() as i32;
        let len = r.u32() as usize;
        let start = (base as i64 + offset as i64) as usize;
        let bytes = &buf[start..start + len];
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        e.name = String::from_utf8_lossy(bytes).into_owned();
    }
    if common & CMN_OBJTYPE != 0 {
        e.kind = r.u32();
    }
    if common & CMN_MODTIME != 0 {
        e.mtime = (r.u64() as i64).clamp(0, u32::MAX as i64) as u32;
        r.u64();
    }
    if common & CMN_FLAGS != 0 {
        e.flags = r.u32();
    }
    if common & CMN_FILEID != 0 {
        e.file_id = r.u64();
    }
    if file & FILE_LINKCOUNT != 0 {
        e.links = r.u32();
    }
    if file & FILE_ALLOCSIZE != 0 {
        e.alloc = r.u64();
    }
    if fork & NEXT_PRIVATESIZE != 0 {
        e.private = Some(r.u64());
    }
    if fork & NEXT_CLONEID != 0 {
        e.clone_id = r.u64();
    }
    if fork & NEXT_CLONE_REFCNT != 0 {
        e.clone_refs = r.u32();
    }
    e
}

/// Calls `visit` for every entry of an open folder.
fn read_entries(fd: &Fd, buf: &mut [u8], mut visit: impl FnMut(Entry)) -> io::Result<()> {
    let mut list = AttrList {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        common: CMN_RETURNED
            | CMN_ERROR
            | CMN_NAME
            | CMN_OBJTYPE
            | CMN_MODTIME
            | CMN_FLAGS
            | CMN_FILEID,
        vol: 0,
        dir: 0,
        file: FILE_LINKCOUNT | FILE_ALLOCSIZE,
        fork: NEXT_PRIVATESIZE | NEXT_CLONEID | NEXT_CLONE_REFCNT,
    };
    loop {
        let n = unsafe {
            getattrlistbulk(
                fd.0,
                &mut list,
                buf.as_mut_ptr().cast(),
                buf.len(),
                FSOPT_ATTR_CMN_EXTENDED,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            return Ok(());
        }
        let mut at = 0;
        for _ in 0..n {
            let len = u32::from_ne_bytes(buf[at..at + 4].try_into().unwrap()) as usize;
            visit(parse_entry(&buf[at..at + len]));
            at += len;
        }
    }
}

/// One file or folder directly inside a folder, read live from disk.
pub struct LiveEntry {
    pub name: String,
    pub is_dir: bool,
    pub alloc: u64,
    pub mtime: u32,
}

pub fn list_live(path: &str) -> io::Result<Vec<LiveEntry>> {
    let fd = open_dir(path)?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; 256 << 10];
    read_entries(&fd, &mut buf, |e| {
        out.push(LiveEntry {
            is_dir: e.kind == VDIR,
            name: e.name,
            alloc: e.alloc,
            mtime: e.mtime,
        })
    })?;
    Ok(out)
}

fn join(parent: &str, name: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn scan_dir(job: Job, parent_ids: &mut Vec<Job>, sh: &Shared, buf: &mut [u8], out: &mut Local) {
    let mut rec = DirRec {
        id: job.id,
        ..DirRec::default()
    };
    let opened = open_dir(&job.path).and_then(|fd| device(&fd).map(|dev| (fd, dev)));
    let result = match opened {
        Ok((_, dev)) if dev != sh.dev => {
            rec.other_device = true;
            Ok(())
        }
        Ok((fd, _)) => read_entries(&fd, buf, |e| {
            if e.error != 0 {
                out.errors.push(ScanError {
                    path: join(&job.path, &e.name),
                    code: e.error as i32,
                });
                return;
            }
            rec.markers |= marker_for(&e.name);
            if e.kind == VDIR {
                // Opening an undownloaded iCloud folder would make macOS fetch it.
                if e.flags & SF_DATALESS != 0 {
                    return;
                }
                let id = sh.next_id.fetch_add(1, Ordering::Relaxed);
                parent_ids.push(Job {
                    id,
                    path: join(&job.path, &e.name),
                });
                out.dirs.push(DirRec {
                    id,
                    parent: job.id,
                    name: e.name,
                    placeholder: true,
                    ..DirRec::default()
                });
                return;
            }
            let mut alloc = e.alloc;
            let mut private = e.private.unwrap_or(alloc).min(alloc);
            let mut clone = None;
            if e.kind == VREG && e.links > 1 {
                clone = Some((HARD_LINK | e.file_id, alloc, e.links));
                private = 0;
                if sh.links.lock().unwrap().insert(e.file_id, ()).is_some() {
                    alloc = 0;
                }
            } else if private < alloc {
                clone = Some((e.clone_id & !HARD_LINK, alloc - private, e.clone_refs));
            }
            if e.name != ".DS_Store" {
                rec.mtime = rec.mtime.max(e.mtime);
            }
            let is_big = e.alloc >= BIG_FILE;
            if let Some((key, shared, refs)) = clone {
                out.clones.push(CloneRec {
                    dir: job.id,
                    file: is_big.then_some(out.files.len() as u32),
                    key,
                    shared,
                    refs,
                });
            }
            rec.files += 1;
            rec.seen_bytes += alloc;
            if is_big {
                out.files.push(FileRec {
                    dir: job.id,
                    name: e.name,
                    alloc,
                    private,
                    mtime: e.mtime,
                });
            } else {
                rec.alloc += alloc;
                rec.private += private;
            }
        }),
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        rec.unreadable = true;
        out.errors.push(ScanError {
            path: job.path,
            code: e.raw_os_error().unwrap_or(0),
        });
    }
    sh.progress
        .files
        .fetch_add(rec.files as u64, Ordering::Relaxed);
    sh.progress
        .bytes
        .fetch_add(rec.seen_bytes, Ordering::Relaxed);
    out.dirs.push(rec);
}

fn worker(sh: &Shared) -> Local {
    let mut out = Local::default();
    let mut buf = vec![0u8; 256 << 10];
    let mut found = Vec::new();
    let mut count = 0u32;
    loop {
        let job = {
            let mut q = sh.queue.lock().unwrap();
            loop {
                if sh.progress.cancel.load(Ordering::Relaxed) {
                    sh.wake.notify_all();
                    return out;
                }
                if let Some(job) = q.jobs.pop() {
                    q.busy += 1;
                    break job;
                }
                if q.busy == 0 {
                    sh.wake.notify_all();
                    return out;
                }
                q = sh.wake.wait(q).unwrap();
            }
        };
        count += 1;
        if count.is_multiple_of(256)
            && let Ok(mut current) = sh.progress.current.try_lock()
        {
            current.clone_from(&job.path);
        }
        scan_dir(job, &mut found, sh, &mut buf, &mut out);
        let mut q = sh.queue.lock().unwrap();
        q.busy -= 1;
        let more = found.len();
        q.jobs.append(&mut found);
        if more > 1 || (more == 0 && q.busy == 0) {
            sh.wake.notify_all();
        } else if more == 1 {
            sh.wake.notify_one();
        }
    }
}

/// Scans `root` without leaving its volume. Returns `None` when cancelled.
pub fn scan(root: &str, progress: &Progress) -> io::Result<Option<(Tree, Vec<ScanError>)>> {
    let dev = device(&open_dir(root)?)?;
    let shared = Shared {
        queue: Mutex::new(Queue {
            jobs: vec![Job {
                id: 0,
                path: root.to_string(),
            }],
            busy: 0,
        }),
        wake: Condvar::new(),
        next_id: AtomicU32::new(1),
        dev,
        links: Mutex::new(HashMap::new()),
        progress,
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let locals: Vec<Local> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads).map(|_| s.spawn(|| worker(&shared))).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    if progress.cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let mut input = BuildInput {
        root: root.to_string(),
        dir_count: shared.next_id.load(Ordering::Relaxed) as usize,
        ..BuildInput::default()
    };
    let mut errors = Vec::new();
    for mut l in locals {
        let base = input.files.len() as u32;
        for c in &mut l.clones {
            c.file = c.file.map(|f| f + base);
        }
        input.dirs.append(&mut l.dirs);
        input.files.append(&mut l.files);
        input.clones.append(&mut l.clones);
        errors.append(&mut l.errors);
    }
    Ok(Some((Tree::build(input), errors)))
}
