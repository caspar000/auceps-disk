//! Everything that changes files: Trash, permanent deletion and moving to another drive.

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use objc2_foundation::{NSFileManager, NSString, NSURL};
use serde::{Deserialize, Serialize};

use crate::rules::in_parallel;

/// Identifies a file on disk, so a path that now points elsewhere is noticed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub dev: u64,
    pub ino: u64,
    pub is_dir: bool,
}

pub fn identity(path: &str) -> io::Result<Identity> {
    let m = fs::symlink_metadata(path)?;
    if m.is_symlink() {
        return Err(io::Error::other("It is a link, not a real file"));
    }
    Ok(Identity {
        dev: m.dev(),
        ino: m.ino(),
        is_dir: m.is_dir(),
    })
}

/// Resolves links in the parent folders, but not in the item itself.
pub fn resolve(path: &str) -> io::Result<String> {
    let p = Path::new(path.trim_end_matches('/'));
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return Err(io::Error::other("Not a file or folder that can be removed"));
    };
    if !p.is_absolute() {
        return Err(io::Error::other("Not a full path"));
    }
    Ok(parent
        .canonicalize()?
        .join(name)
        .to_string_lossy()
        .into_owned())
}

/// Whether macOS will ask for an administrator before removing the item.
pub fn needs_admin(path: &str) -> bool {
    let writable = |p: &Path| {
        std::ffi::CString::new(p.to_string_lossy().as_bytes())
            .is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
    };
    let p = Path::new(path);
    let Ok(m) = fs::symlink_metadata(p) else {
        return false;
    };
    let Some(parent) = p.parent() else {
        return true;
    };
    let me = unsafe { libc::getuid() };
    let sticky = fs::metadata(parent)
        .is_ok_and(|d| d.mode() & 0o1000 != 0 && d.uid() != me && m.uid() != me);
    !writable(parent) || sticky || (m.is_dir() && !writable(p))
}

/// System Integrity Protection. An administrator can't remove these either.
pub fn is_restricted(path: &str) -> bool {
    use std::os::darwin::fs::MetadataExt;
    const SF_RESTRICTED: u32 = 0x0008_0000;
    const SF_NOUNLINK: u32 = 0x0010_0000;
    fs::symlink_metadata(path).is_ok_and(|m| m.st_flags() & (SF_RESTRICTED | SF_NOUNLINK) != 0)
}

pub fn to_trash(path: &str) -> Result<(), String> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| e.localizedDescription().to_string())
}

pub fn permanently(path: &str) -> Result<(), String> {
    let item = identity(path).map_err(|e| e.to_string())?;
    if !item.is_dir {
        return fs::remove_file(path).map_err(|e| e.to_string());
    }
    // Clearing two levels in parallel is several times faster on folders with many small files.
    let children = |p: &Path| -> Vec<PathBuf> {
        fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect()
    };
    let is_dir =
        |p: &PathBuf| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.dev() == item.dev);
    let mut parts = Vec::new();
    for child in children(Path::new(path)) {
        if is_dir(&child) {
            parts.extend(children(&child).into_iter().filter(is_dir));
        }
    }
    // Errors resurface below, where the whole folder is removed.
    in_parallel(&parts, |p| fs::remove_dir_all(p).is_ok());
    fs::remove_dir_all(path).map_err(|e| {
        if Path::new(path).exists() {
            format!("Only partly deleted: {e}")
        } else {
            e.to_string()
        }
    })
}

const ADMIN_SCRIPT: &str = r#"on run argv
set c to "/bin/rm -rf --"
repeat with p in argv
set c to c & " " & quoted form of (p as text)
end repeat
do shell script c with prompt "AucepsDisk wants to permanently delete the items you confirmed." with administrator privileges
end run"#;

/// Deletes items after macOS shows its own password prompt.
pub fn as_admin(paths: &[String]) -> Result<(), String> {
    if paths.is_empty()
        || paths
            .iter()
            .any(|p| !p.starts_with('/') || p.chars().any(char::is_control))
    {
        return Err("Unusual characters in the path".into());
    }
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", ADMIN_SCRIPT, "--"])
        .args(paths)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    Err(if text.contains("-128") {
        "You cancelled the password prompt".into()
    } else {
        text.trim().to_string()
    })
}

fn hash(path: &Path) -> io::Result<blake3::Hash> {
    let mut file = fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hasher.finalize()),
            n => hasher.update(&buf[..n]),
        };
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(from)?;
    if m.is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if m.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy(&e.path(), &to.join(e.file_name()))?;
        }
        return Ok(());
    }
    if !m.is_file() {
        return Err(io::Error::other(format!(
            "{} can't be copied",
            from.display()
        )));
    }
    fs::copy(from, to)?;
    fs::File::options()
        .write(true)
        .open(to)?
        .set_modified(m.modified()?)
}

/// Fails unless every original file has an identical copy.
fn verify(from: &Path, to: &Path) -> io::Result<u64> {
    let differs = || io::Error::other(format!("{} doesn't match its copy", from.display()));
    let m = fs::symlink_metadata(from)?;
    if m.is_symlink() {
        return if fs::read_link(from)? == fs::read_link(to)? {
            Ok(1)
        } else {
            Err(differs())
        };
    }
    if m.is_dir() {
        let mut count = 0;
        for e in fs::read_dir(from)? {
            let e = e?;
            count += verify(&e.path(), &to.join(e.file_name()))?;
        }
        return Ok(count);
    }
    if hash(from)? == hash(to)? {
        Ok(1)
    } else {
        Err(differs())
    }
}

/// Copies an item to another drive and compares every file. The original stays.
pub fn copy_to_drive(
    path: &str,
    folder: &str,
    size: u64,
    free: u64,
) -> Result<(PathBuf, u64), String> {
    let from = Path::new(path);
    let to = Path::new(folder).join(from.file_name().ok_or("No file name")?);
    let device = |p: &Path| fs::metadata(p).map(|m| m.dev()).map_err(|e| e.to_string());
    if device(from)? == device(Path::new(folder))? {
        return Err("Pick a folder on another drive. Moving within a drive frees nothing".into());
    }
    if size + (size / 20) > free {
        return Err("Not enough free space on that drive".into());
    }
    if fs::symlink_metadata(&to).is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    let result = copy(from, &to).and_then(|()| {
        unsafe { libc::sync() };
        verify(from, &to)
    });
    result.map(|count| (to.clone(), count)).map_err(|e| {
        // Everything at `to` came from this copy, because nothing was there before.
        let _ = if to.is_dir() {
            fs::remove_dir_all(&to)
        } else {
            fs::remove_file(&to)
        };
        format!("Nothing was removed. {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(root: &Path) -> PathBuf {
        let item = root.join("it's a \"folder\"");
        for i in 0..40 {
            let d = item.join(format!("{}/{}", i % 5, i));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("f"), vec![i as u8; 9000]).unwrap();
        }
        item
    }

    /// The real script minus the password request.
    #[test]
    fn the_admin_script_deletes_exactly_the_given_paths() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            "a b",
            "$(touch hacked)",
            "it's \"quoted\"; rm x",
            "*",
            "-rf",
            "\u{e9}\\n",
        ];
        for n in names.iter().chain(&["stays"]) {
            fs::create_dir(dir.path().join(n)).unwrap();
        }
        let script = ADMIN_SCRIPT.replace(" with administrator privileges", "");
        assert_ne!(script, ADMIN_SCRIPT);
        let out = Command::new("/usr/bin/osascript")
            .args(["-e", &script, "--"])
            .args(names.iter().map(|n| dir.path().join(n)))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["stays"]);
    }

    #[test]
    fn deletes_a_folder_but_not_what_its_links_point_to() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        fs::create_dir_all(outside.join("deep")).unwrap();
        fs::write(outside.join("deep/keep.txt"), "x").unwrap();
        let item = tree(t.path());
        std::os::unix::fs::symlink(&outside, item.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.join("deep"), item.join("0/link")).unwrap();
        permanently(item.to_str().unwrap()).unwrap();
        assert!(!item.exists() && outside.join("deep/keep.txt").exists());
    }

    #[test]
    fn refuses_a_link() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("real")).unwrap();
        let link = t.path().join("link");
        std::os::unix::fs::symlink(t.path().join("real"), &link).unwrap();
        assert!(permanently(link.to_str().unwrap()).is_err());
        assert!(link.is_symlink());
    }

    #[test]
    fn copies_match_and_a_changed_file_is_noticed() {
        let t = tempfile::tempdir().unwrap();
        let item = tree(t.path());
        std::os::unix::fs::symlink("0/0/f", item.join("link")).unwrap();
        let to = t.path().join("copy");
        copy(&item, &to).unwrap();
        assert_eq!(verify(&item, &to).unwrap(), 41);
        fs::write(to.join("3/3/f"), "changed").unwrap();
        assert!(verify(&item, &to).is_err());
        fs::remove_file(to.join("3/3/f")).unwrap();
        assert!(verify(&item, &to).is_err());
    }

    #[test]
    fn moving_within_one_drive_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let item = tree(t.path());
        let to = t.path().join("to");
        fs::create_dir(&to).unwrap();
        let r = copy_to_drive(item.to_str().unwrap(), to.to_str().unwrap(), 1, u64::MAX);
        assert!(r.unwrap_err().contains("another drive"));
    }

    #[test]
    fn admin_deletion_refuses_control_characters() {
        assert!(as_admin(&["/Library/a\nb".into()]).is_err());
        assert!(as_admin(&["relative".into()]).is_err());
        assert!(as_admin(&[]).is_err());
    }
}
