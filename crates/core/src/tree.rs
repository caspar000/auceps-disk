//! The scan result: every folder and large file, laid out so that a folder's
//! contents are one contiguous range of nodes.

use std::collections::HashMap;
use std::io::{self, Read, Write};

use bytemuck::{Pod, Zeroable};

pub const DATA_VOLUME: &str = "/System/Volumes/Data";

pub mod marker {
    pub const PACKAGE_JSON: u32 = 1;
    pub const JS_LOCK: u32 = 1 << 1;
    pub const CARGO_TOML: u32 = 1 << 2;
    pub const CACHEDIR_TAG: u32 = 1 << 3;
    pub const GIT: u32 = 1 << 4;
    pub const PYVENV: u32 = 1 << 5;
    pub const PY_PROJECT: u32 = 1 << 6;
    pub const PODFILE_LOCK: u32 = 1 << 7;
    pub const POM_XML: u32 = 1 << 8;
    pub const GRADLE: u32 = 1 << 9;
    pub const GODOT: u32 = 1 << 10;
    pub const COMPOSER: u32 = 1 << 11;
}

/// File names worth remembering, because the safety rules look for them.
pub fn marker_for(name: &str) -> u32 {
    match name {
        "package.json" => marker::PACKAGE_JSON,
        "package-lock.json"
        | "pnpm-lock.yaml"
        | "yarn.lock"
        | "bun.lock"
        | "bun.lockb"
        | "npm-shrinkwrap.json" => marker::JS_LOCK,
        "Cargo.toml" => marker::CARGO_TOML,
        "CACHEDIR.TAG" => marker::CACHEDIR_TAG,
        ".git" => marker::GIT,
        "pyvenv.cfg" => marker::PYVENV,
        "pyproject.toml" | "requirements.txt" | "uv.lock" | "Pipfile" | "setup.py" => {
            marker::PY_PROJECT
        }
        "Podfile.lock" => marker::PODFILE_LOCK,
        "pom.xml" => marker::POM_XML,
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => {
            marker::GRADLE
        }
        "project.godot" => marker::GODOT,
        "composer.json" => marker::COMPOSER,
        _ => 0,
    }
}

const IS_FILE: u16 = 1;
const REMOVED: u16 = 2;
const UNREADABLE: u16 = 4;
const DEAD: u32 = u32::MAX;

#[derive(Default)]
pub struct DirRec {
    pub id: u32,
    pub parent: u32,
    pub name: String,
    pub alloc: u64,
    pub private: u64,
    pub seen_bytes: u64,
    pub files: u32,
    pub mtime: u32,
    pub markers: u32,
    pub unreadable: bool,
    pub other_device: bool,
    /// Written by the parent folder: carries only `id`, `parent` and `name`.
    pub placeholder: bool,
}

pub struct FileRec {
    pub dir: u32,
    pub name: String,
    pub alloc: u64,
    pub private: u64,
    pub mtime: u32,
}

pub struct CloneRec {
    pub dir: u32,
    pub file: Option<u32>,
    pub key: u64,
    pub shared: u64,
    pub refs: u32,
}

#[derive(Default)]
pub struct BuildInput {
    pub root: String,
    pub dir_count: usize,
    pub dirs: Vec<DirRec>,
    pub files: Vec<FileRec>,
    pub clones: Vec<CloneRec>,
}

#[derive(Clone, Copy, Pod, Zeroable, Debug)]
#[repr(C)]
pub struct Node {
    /// Disk space of everything inside, counting each hard link once.
    pub alloc: u64,
    /// The part of `alloc` that no other file shares.
    pub private: u64,
    /// Disk space of small files directly inside.
    pub small_alloc: u64,
    name_off: u32,
    pub parent: u32,
    /// One past the last node inside this one.
    pub end: u32,
    pub files: u32,
    pub small_files: u32,
    pub markers: u32,
    /// Newest file directly inside.
    pub mtime: u32,
    /// Newest file anywhere inside.
    pub newest: u32,
    name_len: u16,
    flags: u16,
    _pad: u32,
}

impl Node {
    pub fn is_dir(&self) -> bool {
        self.flags & IS_FILE == 0
    }
    pub fn unreadable(&self) -> bool {
        self.flags & UNREADABLE != 0
    }
    pub fn removed(&self) -> bool {
        self.flags & REMOVED != 0
    }
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct CloneRow {
    shared: u64,
    node: u32,
    group: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Freed {
    /// What Finder or `du` would report.
    pub listed: u64,
    /// What free space would grow by.
    pub frees: u64,
}

pub struct Tree {
    pub root: String,
    pub nodes: Vec<Node>,
    names: Vec<u8>,
    clones: Vec<CloneRow>,
    /// How many files share each group's blocks.
    groups: Vec<u32>,
    firmlinks: Vec<String>,
}

fn read_firmlinks(root: &str) -> Vec<String> {
    if root != DATA_VOLUME {
        return Vec::new();
    }
    std::fs::read_to_string("/usr/share/firmlinks")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split('\t').next())
        .map(str::to_string)
        .collect()
}

fn is_within(path: &str, parent: &str) -> bool {
    path.strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Tree {
    pub fn build(input: BuildInput) -> Tree {
        let n = input.dir_count;
        let mut dirs: Vec<DirRec> = (0..n).map(|_| DirRec::default()).collect();
        for d in input.dirs {
            let slot = &mut dirs[d.id as usize];
            if d.placeholder {
                (slot.parent, slot.name) = (d.parent, d.name);
            } else {
                let (parent, name) = (slot.parent, std::mem::take(&mut slot.name));
                // The parent's record may arrive before or after this one.
                *slot = DirRec { parent, name, ..d };
            }
        }
        // Children always get a higher id than their parent, so one backwards pass sums up.
        let mut total: Vec<(u64, u64, u32, u32)> = dirs
            .iter()
            .map(|d| (d.alloc, d.private, d.files, d.mtime))
            .collect();
        let mut kids: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut files_in: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (i, f) in input.files.iter().enumerate() {
            let t = &mut total[f.dir as usize];
            t.0 += f.alloc;
            t.1 += f.private;
            t.3 = t.3.max(f.mtime);
            files_in[f.dir as usize].push(i as u32);
        }
        for id in (1..n).rev() {
            if dirs[id].other_device {
                continue;
            }
            let (t, p) = (total[id], dirs[id].parent as usize);
            kids[p].push(id as u32);
            total[p] = (
                total[p].0 + t.0,
                total[p].1 + t.1,
                total[p].2 + t.2,
                total[p].3.max(t.3),
            );
        }

        let mut nodes: Vec<Node> = Vec::with_capacity(n + input.files.len());
        let mut names: Vec<u8> = Vec::new();
        let mut dir_node = vec![0u32; n];
        let mut file_node = vec![0u32; input.files.len()];
        enum Step {
            Dir(u32, u32),
            File(u32, u32),
            Close(u32),
        }
        let mut stack = vec![Step::Dir(0, 0)];
        while let Some(step) = stack.pop() {
            let at = nodes.len() as u32;
            match step {
                Step::Close(i) => nodes[i as usize].end = at,
                Step::File(f, parent) => {
                    let r = &input.files[f as usize];
                    file_node[f as usize] = at;
                    nodes.push(Node {
                        alloc: r.alloc,
                        private: r.private,
                        small_alloc: 0,
                        name_off: names.len() as u32,
                        parent,
                        end: at + 1,
                        files: 1,
                        small_files: 0,
                        markers: 0,
                        mtime: r.mtime,
                        newest: r.mtime,
                        name_len: r.name.len() as u16,
                        flags: IS_FILE,
                        _pad: 0,
                    });
                    names.extend_from_slice(r.name.as_bytes());
                }
                Step::Dir(d, parent) => {
                    let (r, t) = (&dirs[d as usize], total[d as usize]);
                    let big = files_in[d as usize].len() as u32;
                    dir_node[d as usize] = at;
                    nodes.push(Node {
                        alloc: t.0,
                        private: t.1,
                        small_alloc: r.alloc,
                        name_off: names.len() as u32,
                        parent,
                        end: 0,
                        files: t.2,
                        small_files: r.files - big.min(r.files),
                        markers: r.markers,
                        mtime: r.mtime,
                        newest: t.3,
                        name_len: r.name.len() as u16,
                        flags: if r.unreadable { UNREADABLE } else { 0 },
                        _pad: 0,
                    });
                    names.extend_from_slice(r.name.as_bytes());
                    stack.push(Step::Close(at));
                    let mut inner: Vec<(u64, Step)> = kids[d as usize]
                        .iter()
                        .map(|&k| (total[k as usize].0, Step::Dir(k, at)))
                        .chain(
                            files_in[d as usize]
                                .iter()
                                .map(|&f| (input.files[f as usize].alloc, Step::File(f, at))),
                        )
                        .collect();
                    // Popped from the end, so the largest comes out first.
                    inner.sort_by_key(|(size, _)| *size);
                    stack.extend(inner.into_iter().map(|(_, s)| s));
                }
            }
        }

        let mut ids: HashMap<u64, u32> = HashMap::new();
        let mut seen: Vec<u32> = Vec::new();
        let mut refs: Vec<u32> = Vec::new();
        let mut clones: Vec<CloneRow> = input
            .clones
            .iter()
            .map(|c| {
                let group = *ids.entry(c.key).or_insert_with(|| {
                    seen.push(0);
                    refs.push(0);
                    seen.len() as u32 - 1
                });
                seen[group as usize] += 1;
                refs[group as usize] = refs[group as usize].max(c.refs);
                CloneRow {
                    shared: c.shared,
                    group,
                    node: c
                        .file
                        .map_or(dir_node[c.dir as usize], |f| file_node[f as usize]),
                }
            })
            .collect();
        clones.sort_unstable_by_key(|c| c.node);
        let groups = seen.iter().zip(&refs).map(|(s, r)| *s.max(r)).collect();
        let firmlinks = read_firmlinks(&input.root);
        Tree {
            root: input.root,
            nodes,
            names,
            clones,
            groups,
            firmlinks,
        }
    }

    pub fn node(&self, i: u32) -> &Node {
        &self.nodes[i as usize]
    }

    pub fn name(&self, i: u32) -> &str {
        let n = self.node(i);
        let at = n.name_off as usize;
        std::str::from_utf8(&self.names[at..at + n.name_len as usize]).unwrap_or("")
    }

    /// Folders and large files directly inside, largest first.
    pub fn children(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let end = self.node(i).end;
        let mut next = i + 1;
        std::iter::from_fn(move || {
            while next < end {
                let current = next;
                let node = self.node(current);
                next = node.end;
                if !node.removed() {
                    return Some(current);
                }
            }
            None
        })
    }

    pub fn child(&self, i: u32, name: &str) -> Option<u32> {
        self.children(i).find(|&c| self.name(c) == name)
    }

    /// Every node inside `i`, itself included, skipping folders that `enter` rejects.
    pub fn walk(&self, i: u32, mut enter: impl FnMut(u32) -> bool) {
        let mut at = i;
        let end = self.node(i).end;
        while at < end {
            let node = self.node(at);
            at = if node.removed() || !enter(at) {
                node.end
            } else {
                at + 1
            };
        }
    }

    fn raw_path(&self, i: u32) -> String {
        let mut parts = Vec::new();
        let mut at = i;
        while at != 0 {
            parts.push(self.name(at));
            at = self.node(at).parent;
        }
        parts.push(self.root.trim_end_matches('/'));
        parts.reverse();
        parts.join("/")
    }

    /// The path a person would use, such as `/Users/me` instead of
    /// `/System/Volumes/Data/Users/me`.
    pub fn path(&self, i: u32) -> String {
        let raw = self.raw_path(i);
        if self.root != DATA_VOLUME {
            return if raw.is_empty() { "/".into() } else { raw };
        }
        if i == 0 {
            return "/".into();
        }
        let short = &raw[DATA_VOLUME.len()..];
        if self.firmlinks.iter().any(|f| is_within(short, f)) {
            short.to_string()
        } else {
            raw
        }
    }

    pub fn find(&self, path: &str) -> Option<u32> {
        let path = if path.len() > 1 {
            path.trim_end_matches('/')
        } else {
            path
        };
        let rest = match path.strip_prefix(self.root.trim_end_matches('/')) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => rest,
            _ if self.root == DATA_VOLUME && path.starts_with('/') => path,
            _ => return None,
        };
        rest.split('/')
            .filter(|p| !p.is_empty())
            .try_fold(0, |at, part| self.child(at, part))
    }

    /// Like `find`, but settles for the closest folder that was scanned.
    pub fn find_nearest(&self, path: &str) -> u32 {
        let mut p = path;
        loop {
            if let Some(i) = self.find(p) {
                return i;
            }
            match p.rfind('/') {
                Some(0) | None => return 0,
                Some(at) => p = &p[..at],
            }
        }
    }

    fn clone_range(&self, i: u32) -> std::ops::Range<usize> {
        let end = self.node(i).end;
        let from = self.clones.partition_point(|c| c.node < i);
        let to = self.clones.partition_point(|c| c.node < end);
        from..to
    }

    /// Drops nodes that sit inside another node of the same selection.
    fn outermost(&self, nodes: &[u32]) -> Vec<u32> {
        let mut sorted = nodes.to_vec();
        sorted.sort_unstable();
        let mut out: Vec<u32> = Vec::new();
        for i in sorted {
            if out.last().is_none_or(|&last| i >= self.node(last).end) {
                out.push(i);
            }
        }
        out
    }

    /// Space freed by deleting all of `nodes` together. Shared blocks count only
    /// when every file that shares them is part of the selection.
    pub fn freed(&self, nodes: &[u32]) -> Freed {
        let mut out = Freed::default();
        let mut hit: HashMap<u32, (u32, u64)> = HashMap::new();
        for i in self.outermost(nodes) {
            let n = self.node(i);
            if n.removed() {
                continue;
            }
            out.listed += n.alloc;
            out.frees += n.private;
            for c in &self.clones[self.clone_range(i)] {
                if c.group != DEAD {
                    let e = hit.entry(c.group).or_default();
                    e.0 += 1;
                    e.1 = e.1.max(c.shared);
                }
            }
        }
        for (group, (count, shared)) in hit {
            if count >= self.groups[group as usize] {
                out.frees += shared;
            }
        }
        out
    }

    /// Space used by the whole scan with shared blocks counted once.
    pub fn unique_bytes(&self) -> u64 {
        let mut largest = vec![0u64; self.groups.len()];
        for c in self.clones.iter().filter(|c| c.group != DEAD) {
            let slot = &mut largest[c.group as usize];
            *slot = (*slot).max(c.shared);
        }
        self.node(0).private + largest.iter().sum::<u64>()
    }

    /// Takes a deleted item out of the scan without rescanning.
    pub fn remove(&mut self, i: u32) {
        let gone = *self.node(i);
        if i == 0 || gone.removed() {
            return;
        }
        for at in self.clone_range(i) {
            let group = self.clones[at].group;
            if group != DEAD {
                self.groups[group as usize] = self.groups[group as usize].saturating_sub(1);
                self.clones[at].group = DEAD;
            }
        }
        self.nodes[i as usize].flags |= REMOVED;
        let mut at = gone.parent;
        loop {
            let n = &mut self.nodes[at as usize];
            n.alloc = n.alloc.saturating_sub(gone.alloc);
            n.private = n.private.saturating_sub(gone.private);
            n.files = n.files.saturating_sub(gone.files);
            if at == 0 {
                break;
            }
            at = n.parent;
        }
    }

    pub fn write_to(&self, w: &mut impl Write) -> io::Result<()> {
        w.write_all(MAGIC)?;
        for part in [
            self.root.as_bytes(),
            &self.names,
            bytemuck::cast_slice(&self.nodes),
            bytemuck::cast_slice(&self.clones),
            bytemuck::cast_slice(&self.groups),
        ] {
            w.write_all(&(part.len() as u64).to_le_bytes())?;
            w.write_all(part)?;
        }
        Ok(())
    }

    pub fn read_from(r: &mut impl Read) -> io::Result<Tree> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "not a saved scan");
        let mut magic = [0u8; MAGIC.len()];
        r.read_exact(&mut magic)?;
        if magic != *MAGIC {
            return Err(bad());
        }
        let root = String::from_utf8(read_part::<u8>(r)?).map_err(|_| bad())?;
        let names = read_part(r)?;
        let nodes: Vec<Node> = read_part(r)?;
        let clones: Vec<CloneRow> = read_part(r)?;
        let groups: Vec<u32> = read_part(r)?;
        let count = nodes.len() as u32;
        let sound = count > 0
            && nodes.iter().enumerate().all(|(i, n)| {
                n.end as usize > i
                    && n.end <= count
                    && (n.parent as usize) <= i
                    && n.name_off as usize + n.name_len as usize <= names.len()
            })
            && clones
                .iter()
                .all(|c| c.group == DEAD || (c.group as usize) < groups.len());
        if !sound {
            return Err(bad());
        }
        let firmlinks = read_firmlinks(&root);
        Ok(Tree {
            root,
            nodes,
            names,
            clones,
            groups,
            firmlinks,
        })
    }
}

const MAGIC: &[u8; 8] = b"AUCEPS01";

fn read_part<T: Pod>(r: &mut impl Read) -> io::Result<Vec<T>> {
    let mut len = [0u8; 8];
    r.read_exact(&mut len)?;
    let len = u64::from_le_bytes(len) as usize;
    let size = std::mem::size_of::<T>();
    if !len.is_multiple_of(size) || len > 16 << 30 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut out: Vec<T> = vec![T::zeroed(); len / size];
    r.read_exact(bytemuck::cast_slice_mut(&mut out))?;
    Ok(out)
}
