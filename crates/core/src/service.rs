//! The app's state and every action on it. The window and the agent both go through here.

use std::collections::HashMap;
use std::fs;
use std::io::{BufReader, BufWriter, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::apps::Apps;
use crate::protect::{Guard, Protection, is_within};
use crate::remove::{self, Identity};
use crate::rules::{self, Band, Candidate, Context, Kind};
use crate::scan::{self, Progress};
use crate::tree::{DATA_VOLUME, Freed, Tree, marker};
use crate::usage::Usage;
use crate::{git, volumes};

pub type Reply = Result<Value, String>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    pub path: String,
    pub identity: Identity,
    /// Size of a file too small to have its own place in the scan.
    pub small_size: u64,
    /// `None` when the user added it.
    pub agent: Option<String>,
    pub reason: Option<String>,
    pub confidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Keep {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Opinion {
    pub agent: String,
    pub verdict: String,
    pub confidence: String,
    pub reason: String,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    staged: Vec<Staged>,
    keeps: Vec<Keep>,
    opinions: HashMap<String, Opinion>,
    agent_enabled: bool,
}
impl Default for Saved {
    fn default() -> Self {
        Saved {
            staged: Vec::new(),
            keeps: Vec::new(),
            opinions: HashMap::new(),
            agent_enabled: true,
        }
    }
}

pub struct Scan {
    pub tree: Tree,
    pub name: String,
    pub finished_at: u32,
    pub errors: usize,
    /// Used by the scanned volume. Zero when only a folder was scanned.
    pub volume_used: u64,
    /// Used by macOS and other volumes that share the drive.
    pub others_used: u64,
    /// Moved to the Trash since the scan, so still on the drive.
    pub trashed: u64,
    pub candidates: Vec<Candidate>,
    pub analyzed: bool,
}

#[derive(Serialize, Deserialize)]
struct ScanHeader {
    name: String,
    finished_at: u32,
    errors: usize,
    volume_used: u64,
    others_used: u64,
    trashed: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub path: String,
    pub ok: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub mode: String,
    pub running: bool,
    pub total: usize,
    pub current: Option<String>,
    pub results: Vec<Outcome>,
    pub free_before: u64,
    pub free_after: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Warning {
    pub code: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub path: String,
    pub listed: u64,
    pub locked: Option<String>,
    /// Each needs the user's explicit agreement.
    pub warnings: Vec<Warning>,
    pub note: Option<String>,
    pub admin: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Confirmed {
    pub path: String,
    #[serde(default)]
    pub accepted: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct AgentEvent {
    time: u32,
    agent: String,
    text: String,
}

pub struct Service {
    pub home: String,
    data_dir: PathBuf,
    protection: Protection,
    saved: Mutex<Saved>,
    scan: RwLock<Option<Scan>>,
    progress: Mutex<Option<(String, Arc<Progress>)>>,
    analyzing: AtomicBool,
    job: Mutex<Option<Job>>,
    usage: Mutex<Option<(Instant, Arc<Usage>)>>,
    events: Mutex<Vec<AgentEvent>>,
    revision: AtomicU64,
    notify: Box<dyn Fn() + Send + Sync>,
    last_error: Mutex<Option<String>>,
}

pub fn now() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32)
}

fn private_file(path: &Path) -> std::io::Result<fs::File> {
    fs::File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

fn overlaps(a: &str, b: &str) -> bool {
    is_within(a, b) || is_within(b, a)
}

impl Service {
    pub fn new(
        home: &str,
        data_dir: &Path,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Arc<Service>> {
        fs::create_dir_all(data_dir)?;
        fs::set_permissions(data_dir, fs::Permissions::from_mode(0o700))?;
        let saved = fs::read(data_dir.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Ok(Arc::new(Service {
            home: home.to_string(),
            protection: Protection::new(home, &data_dir.to_string_lossy()),
            data_dir: data_dir.to_path_buf(),
            saved: Mutex::new(saved),
            scan: RwLock::new(None),
            progress: Mutex::new(None),
            analyzing: AtomicBool::new(false),
            job: Mutex::new(None),
            usage: Mutex::new(None),
            events: Mutex::new(Vec::new()),
            revision: AtomicU64::new(1),
            notify: Box::new(notify),
            last_error: Mutex::new(None),
        }))
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
        (self.notify)();
    }

    fn save_state(&self, saved: &Saved) {
        let write = || -> std::io::Result<()> {
            let tmp = self.data_dir.join("state.json.tmp");
            private_file(&tmp)?.write_all(&serde_json::to_vec_pretty(saved)?)?;
            fs::rename(tmp, self.data_dir.join("state.json"))
        };
        if let Err(e) = write() {
            *self.last_error.lock().unwrap() = Some(format!("Couldn't save settings: {e}"));
        }
    }

    fn edit<R>(&self, f: impl FnOnce(&mut Saved) -> R) -> R {
        let r = {
            let mut saved = self.saved.lock().unwrap();
            let r = f(&mut saved);
            self.save_state(&saved);
            r
        };
        self.changed();
        r
    }

    fn with_scan<R>(&self, f: impl FnOnce(&Scan) -> Result<R, String>) -> Result<R, String> {
        let scan = self.scan.read().unwrap();
        f(scan.as_ref().ok_or("Nothing has been scanned yet")?)
    }

    // ---- Scanning ----

    pub fn load_last_scan(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            let read = || -> std::io::Result<Scan> {
                let mut r = BufReader::with_capacity(
                    1 << 20,
                    fs::File::open(me.data_dir.join("last-scan.bin"))?,
                );
                let mut line = String::new();
                std::io::BufRead::read_line(&mut r, &mut line)?;
                let h: ScanHeader = serde_json::from_str(&line)?;
                Ok(Scan {
                    tree: Tree::read_from(&mut r)?,
                    name: h.name,
                    finished_at: h.finished_at,
                    errors: h.errors,
                    volume_used: h.volume_used,
                    others_used: h.others_used,
                    trashed: h.trashed,
                    candidates: Vec::new(),
                    analyzed: false,
                })
            };
            if let Ok(scan) = read() {
                {
                    let mut slot = me.scan.write().unwrap();
                    if slot.is_some() {
                        return;
                    }
                    *slot = Some(scan);
                }
                me.changed();
                me.analyze();
            }
        });
    }

    fn save_scan(&self) {
        let write = || -> std::io::Result<()> {
            let scan = self.scan.read().unwrap();
            let Some(s) = scan.as_ref() else {
                return Ok(());
            };
            let tmp = self.data_dir.join("last-scan.tmp");
            let mut w = BufWriter::with_capacity(1 << 20, private_file(&tmp)?);
            let header = ScanHeader {
                name: s.name.clone(),
                finished_at: s.finished_at,
                errors: s.errors,
                volume_used: s.volume_used,
                others_used: s.others_used,
                trashed: s.trashed,
            };
            serde_json::to_writer(&mut w, &header)?;
            w.write_all(b"\n")?;
            s.tree.write_to(&mut w)?;
            w.flush()?;
            fs::rename(tmp, self.data_dir.join("last-scan.bin"))
        };
        if let Err(e) = write() {
            *self.last_error.lock().unwrap() = Some(format!("Couldn't save the scan: {e}"));
        }
    }

    pub fn start_scan(self: &Arc<Self>, path: &str) -> Reply {
        let volume = volumes::list().into_iter().find(|v| v.path == path);
        let root = if volume.is_some() || path == "/" {
            if path == "/" {
                DATA_VOLUME.to_string()
            } else {
                path.to_string()
            }
        } else {
            Path::new(path)
                .canonicalize()
                .map_err(|e| format!("{path}: {e}"))?
                .to_string_lossy()
                .into_owned()
        };
        if !Path::new(&root).is_dir() {
            return Err("Pick a folder or a drive".into());
        }
        if self.is_deleting() {
            return Err("Wait until the current deletion finishes".into());
        }
        let progress = Arc::new(Progress::default());
        {
            let mut slot = self.progress.lock().unwrap();
            if slot.is_some() {
                return Err("A scan is already running".into());
            }
            *slot = Some((root.clone(), progress.clone()));
        }
        self.changed();
        let me = self.clone();
        std::thread::spawn(move || {
            let result = scan::scan(&root, &progress);
            match result {
                Ok(Some((tree, errors))) => {
                    let volume = volumes::list().into_iter().find(|v| v.path == root);
                    let used = volume.as_ref().map_or(0, |v| v.used);
                    *me.scan.write().unwrap() = Some(Scan {
                        name: volume.as_ref().map_or_else(
                            || root.rsplit('/').next().unwrap_or(&root).to_string(),
                            |v| v.name.clone(),
                        ),
                        finished_at: now(),
                        errors: errors.len(),
                        volume_used: used,
                        others_used: volume
                            .filter(|v| v.startup)
                            .map_or(0, |v| v.total.saturating_sub(v.free + v.used)),
                        trashed: 0,
                        tree,
                        candidates: Vec::new(),
                        analyzed: false,
                    });
                    *me.progress.lock().unwrap() = None;
                    me.changed();
                    me.save_scan();
                    me.analyze();
                }
                Ok(None) => {
                    *me.progress.lock().unwrap() = None;
                    me.changed();
                }
                Err(e) => {
                    *me.last_error.lock().unwrap() = Some(format!("The scan failed: {e}"));
                    *me.progress.lock().unwrap() = None;
                    me.changed();
                }
            }
        });
        Ok(json!({"started": true}))
    }

    fn analyze(&self) {
        self.analyzing.store(true, Ordering::Relaxed);
        self.changed();
        let usage = self.usage(true);
        let found = {
            let scan = self.scan.read().unwrap();
            scan.as_ref().map(|s| {
                let apps = Apps::collect(&s.tree);
                let cx = Context {
                    home: &self.home,
                    now: now(),
                    protection: &self.protection,
                    usage: &usage,
                    apps: &apps,
                };
                let mut found = rules::analyze(&s.tree, &cx);
                // A saved scan can list items that are gone by now.
                found.retain(|c| fs::symlink_metadata(&c.path).is_ok());
                (s.finished_at, s.tree.root.clone(), found)
            })
        };
        if let Some((finished_at, root, found)) = found
            && let Some(s) = self.scan.write().unwrap().as_mut()
            && s.finished_at == finished_at
            && s.tree.root == root
        {
            s.candidates = found;
            s.analyzed = true;
        }
        self.analyzing.store(false, Ordering::Relaxed);
        self.changed();
    }

    fn usage(&self, fresh: bool) -> Arc<Usage> {
        let mut slot = self.usage.lock().unwrap();
        if let Some((at, usage)) = slot.as_ref()
            && !fresh
            && at.elapsed().as_secs() < 30
        {
            return usage.clone();
        }
        let usage = Arc::new(Usage::collect(&self.home));
        *slot = Some((Instant::now(), usage.clone()));
        usage
    }

    // ---- Reading ----

    pub fn status(&self) -> Value {
        let progress = self.progress.lock().unwrap().as_ref().map(|(root, p)| {
            json!({
                "root": root,
                "files": p.files.load(Ordering::Relaxed),
                "bytes": p.bytes.load(Ordering::Relaxed),
                "current": p.current.lock().unwrap().clone(),
            })
        });
        let scan = self.scan.read().unwrap().as_ref().map(|s| {
            let unique = s.tree.unique_bytes();
            json!({
                "root": s.tree.path(0),
                "scanRoot": s.tree.root,
                "name": s.name,
                "finishedAt": s.finished_at,
                "files": s.tree.node(0).files,
                "unreadable": s.errors,
                "listed": s.tree.node(0).alloc,
                "unique": unique,
                "analyzed": s.analyzed,
            })
        });
        let saved = self.saved.lock().unwrap();
        json!({
            "revision": self.revision.load(Ordering::Relaxed),
            "home": self.home,
            "progress": progress,
            "analyzing": self.analyzing.load(Ordering::Relaxed),
            "scan": scan,
            "job": *self.job.lock().unwrap(),
            "fullDiskAccess": has_full_disk_access(),
            "agentEnabled": saved.agent_enabled,
            "agentEvents": *self.events.lock().unwrap(),
            "error": self.last_error.lock().unwrap().take(),
        })
    }

    fn segment(&self, s: &Scan, i: u32) -> Value {
        let t = &s.tree;
        let path = t.path(i);
        let n = t.node(i);
        let (safe, review) = band_bytes(s, i);
        json!({
            "path": path,
            "name": if i == 0 { &s.name } else { t.name(i) },
            "size": n.alloc,
            "isDir": n.is_dir(),
            "files": n.files,
            "kind": rules::kind(t, &self.home, i),
            "safety": self.safety(s, i, &path),
            "safe": safe,
            "review": review,
        })
    }

    /// `safe`, `review`, `unknown`, `mixed`, `protected` or `locked`.
    fn safety(&self, s: &Scan, i: u32, path: &str) -> &'static str {
        if let Some(c) = candidate_for(s, i) {
            return match c.band {
                Band::Safe => "safe",
                Band::Review => "review",
                Band::Unknown => "unknown",
            };
        }
        let (safe, review) = band_bytes(s, i);
        if safe + review > 0 {
            return "mixed";
        }
        match self.protection.check_path(path) {
            Guard::Locked(_) => "locked",
            Guard::Protected(_) => "protected",
            Guard::Open => "unknown",
        }
    }

    /// The sunburst: `depth` rings around `path`, with slivers merged.
    pub fn chart(&self, path: &str, depth: usize) -> Reply {
        self.with_scan(|s| {
            let at = s.tree.find_nearest(path);
            let extra = if at == 0 { hidden_parts(s) } else { Vec::new() };
            let total = s.tree.node(at).alloc + extra.iter().map(|(_, size, _)| size).sum::<u64>();
            let mut root = self.chart_node(s, at, depth.min(8), total / 300);
            root["size"] = json!(total);
            let kids = root["children"].as_array_mut().unwrap();
            for (name, size, about) in extra {
                kids.push(json!({"path": null, "name": name, "size": size, "about": about, "isDir": false, "files": 0, "kind": Kind::System, "safety": "locked", "safe": 0, "review": 0, "children": []}));
            }
            kids.sort_by_key(|k| std::cmp::Reverse(k["size"].as_u64()));
            Ok(root)
        })
    }

    fn chart_node(&self, s: &Scan, i: u32, depth: usize, smallest: u64) -> Value {
        let mut node = self.segment(s, i);
        let mut kids = Vec::new();
        if depth > 0 {
            let (mut rest, mut count) = (
                s.tree.node(i).small_alloc,
                s.tree.node(i).small_files as u64,
            );
            for c in s.tree.children(i) {
                if s.tree.node(c).alloc >= smallest.max(1) {
                    kids.push(self.chart_node(s, c, depth - 1, smallest));
                } else {
                    rest += s.tree.node(c).alloc;
                    count += 1;
                }
            }
            if rest >= smallest.max(1) {
                kids.push(json!({"path": null, "name": format!("{count} smaller items"), "size": rest, "isDir": false, "files": count, "kind": node["kind"], "safety": if node["safety"] == "mixed" { json!("unknown") } else { node["safety"].clone() }, "safe": 0, "review": 0, "children": []}));
            }
        }
        node["children"] = json!(kids);
        node
    }

    pub fn list(&self, path: &str) -> Reply {
        self.with_scan(|s| {
            let t = &s.tree;
            let at = t.find_nearest(path);
            let at = if t.node(at).is_dir() { at } else { t.node(at).parent };
            let mut entries: Vec<Value> = t.children(at).take(1000).map(|c| self.segment(s, c)).collect();
            let here = t.path(at);
            if t.node(at).small_files > 0 {
                let mut small: Vec<_> = scan::list_live(&here).unwrap_or_default().into_iter().filter(|e| !e.is_dir && e.alloc < scan::BIG_FILE).collect();
                small.sort_by_key(|e| std::cmp::Reverse(e.alloc));
                let kind = json!(rules::kind(t, &self.home, at));
                for e in small.iter().take(200) {
                    let full = format!("{}/{}", here.trim_end_matches('/'), e.name);
                    entries.push(json!({"path": full, "name": e.name, "size": e.alloc, "isDir": false, "files": 1, "kind": kind, "safety": "unknown", "safe": 0, "review": 0}));
                }
                if small.len() > 200 {
                    let size: u64 = small[200..].iter().map(|e| e.alloc).sum();
                    entries.push(json!({"path": null, "name": format!("{} smaller files", small.len() - 200), "size": size, "isDir": false, "files": small.len() - 200, "kind": kind, "safety": "unknown", "safe": 0, "review": 0}));
                }
            }
            if at == 0 {
                for (name, size, about) in hidden_parts(s) {
                    entries.push(json!({"path": null, "name": name, "size": size, "about": about, "isDir": false, "files": 0, "kind": Kind::System, "safety": "locked", "safe": 0, "review": 0}));
                }
            }
            entries.sort_by_key(|e| std::cmp::Reverse(e["size"].as_u64()));
            let mut crumbs = Vec::new();
            let mut i = at;
            loop {
                crumbs.push(json!({"path": t.path(i), "name": if i == 0 { &s.name } else { t.name(i) }}));
                if i == 0 {
                    break;
                }
                i = t.node(i).parent;
            }
            crumbs.reverse();
            Ok(json!({"path": here, "crumbs": crumbs, "size": t.node(at).alloc, "entries": entries}))
        })
    }

    pub fn item(&self, path: &str) -> Reply {
        let usage = self.usage(false);
        let saved = self.saved.lock().unwrap();
        let keep = saved
            .keeps
            .iter()
            .find(|k| is_within(path, &k.path))
            .cloned();
        let opinion = saved.opinions.get(path).cloned();
        let staged = saved.staged.iter().any(|x| is_within(path, &x.path));
        drop(saved);
        self.with_scan(|s| {
            let node = s.tree.find(path);
            let guard = self.protection.check(path, node.map(|n| (&s.tree, n)));
            let candidate = node.and_then(|n| candidate_for(s, n));
            let (protected, locked) = match guard {
                Guard::Open => (None, None),
                Guard::Protected(why) => (Some(why), None),
                Guard::Locked(why) => (None, Some(why)),
            };
            let freed = match node {
                Some(n) => s.tree.freed(&[n]),
                None => {
                    use std::os::unix::fs::MetadataExt;
                    let size = fs::symlink_metadata(path)
                        .map_err(|e| e.to_string())?
                        .blocks()
                        * 512;
                    Freed {
                        listed: size,
                        frees: size,
                    }
                }
            };
            Ok(json!({
                "path": path,
                "name": path.rsplit('/').next(),
                "listed": freed.listed,
                "frees": freed.frees,
                "isDir": node.is_none_or(|n| s.tree.node(n).is_dir()) && Path::new(path).is_dir(),
                "files": node.map_or(1, |n| s.tree.node(n).files),
                "newest": node.map(|n| s.tree.node(n).newest).filter(|&n| n > 0),
                "lastOpened": last_opened(path),
                "kind": node.map(|n| rules::kind(&s.tree, &self.home, n)),
                "safety": node.map_or("unknown", |n| self.safety(s, n, path)),
                "rule": candidate,
                "inUse": candidate.and_then(|c| c.in_use.as_deref()).or(usage.user_of(path)),
                "protected": protected,
                "locked": locked,
                "keep": keep,
                "opinion": opinion,
                "staged": staged,
            }))
        })
    }

    pub fn suggestions(&self) -> Reply {
        let saved = self.saved.lock().unwrap();
        let (keeps, staged) = (saved.keeps.clone(), saved.staged.clone());
        drop(saved);
        self.with_scan(|s| {
            let shown: Vec<&Candidate> = s
                .candidates
                .iter()
                .filter(|c| c.suggested && !s.tree.node(c.node).removed() && !keeps.iter().any(|k| overlaps(&c.path, &k.path)))
                .collect();
            let mut groups = Vec::new();
            for g in rules::GROUPS {
                let mut items: Vec<&&Candidate> = shown.iter().filter(|c| c.group == g.id).collect();
                if items.is_empty() {
                    continue;
                }
                items.sort_by_key(|c| std::cmp::Reverse(s.tree.node(c.node).alloc));
                let freed = s.tree.freed(&items.iter().map(|c| c.node).collect::<Vec<_>>());
                let rows: Vec<Value> = items
                    .iter()
                    .map(|c| {
                        json!({
                            "path": c.path, "label": c.label, "listed": s.tree.node(c.node).alloc, "score": c.score,
                            "band": c.band, "lastUsed": c.last_used, "restore": c.restore,
                            "staged": staged.iter().any(|x| is_within(&c.path, &x.path)),
                        })
                    })
                    .collect();
                groups.push(json!({"id": g.id, "title": g.title, "about": g.about, "listed": freed.listed, "frees": freed.frees, "items": rows}));
            }
            groups.sort_by_key(|g| std::cmp::Reverse(g["frees"].as_u64()));
            let total = |band: Option<Band>| {
                let nodes: Vec<u32> = shown.iter().filter(|c| band.is_none_or(|b| b == c.band)).map(|c| c.node).collect();
                s.tree.freed(&nodes).frees
            };
            Ok(json!({"analyzed": s.analyzed, "groups": groups, "safeFrees": total(Some(Band::Safe)), "allFrees": total(None)}))
        })
    }

    /// Without a path, looks through the whole scan.
    pub fn largest(&self, path: Option<&str>, limit: usize) -> Reply {
        self.with_scan(|s| {
            let at = match path {
                Some(p) => s.tree.find(p).ok_or("That path isn't in the scan")?,
                None => 0,
            };
            // Folders that owe most of their size to one subfolder say little, so skip them.
            let mut found = Vec::new();
            s.tree.walk(at, |i| {
                let n = s.tree.node(i);
                let biggest = s
                    .tree
                    .children(i)
                    .next()
                    .map_or(0, |c| s.tree.node(c).alloc);
                if i != at && n.alloc >= scan::BIG_FILE && biggest < n.alloc / 10 * 7 {
                    found.push(i);
                }
                n.is_dir()
            });
            found.sort_by_key(|&i| std::cmp::Reverse(s.tree.node(i).alloc));
            Ok(json!(
                found
                    .into_iter()
                    .take(limit.min(200))
                    .map(|i| self.segment(s, i))
                    .collect::<Vec<_>>()
            ))
        })
    }

    pub fn search(&self, query: &str, limit: usize) -> Reply {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Err("Type something to search for".into());
        }
        self.with_scan(|s| {
            let mut found = Vec::new();
            s.tree.walk(0, |i| {
                let hit = i != 0 && s.tree.name(i).to_lowercase().contains(&query);
                if hit {
                    found.push(i);
                }
                !hit
            });
            found.sort_by_key(|&i| std::cmp::Reverse(s.tree.node(i).alloc));
            Ok(json!(
                found
                    .into_iter()
                    .take(limit.min(200))
                    .map(|i| self.segment(s, i))
                    .collect::<Vec<_>>()
            ))
        })
    }

    // ---- Delete area ----

    pub fn staged(&self) -> Value {
        let staged = self.saved.lock().unwrap().staged.clone();
        let scan = self.scan.read().unwrap();
        let Some(s) = scan.as_ref() else {
            let items: Vec<Value> = staged.iter().map(|x| json!({"path": x.path, "name": x.path.rsplit('/').next(), "listed": x.small_size, "agent": x.agent, "reason": x.reason, "confidence": x.confidence})).collect();
            return json!({"items": items, "listed": 0, "frees": 0, "offer": null});
        };
        let nodes: Vec<u32> = staged.iter().filter_map(|x| s.tree.find(&x.path)).collect();
        let small: u64 = staged
            .iter()
            .filter(|x| s.tree.find(&x.path).is_none())
            .map(|x| x.small_size)
            .sum();
        let freed = s.tree.freed(&nodes);
        let items: Vec<Value> = staged
            .iter()
            .map(|x| {
                let node = s.tree.find(&x.path);
                let c = node.and_then(|n| candidate_for(s, n));
                json!({
                    "path": x.path,
                    "name": x.path.rsplit('/').next(),
                    "listed": node.map_or(x.small_size, |n| s.tree.node(n).alloc),
                    "agent": x.agent,
                    "reason": x.reason,
                    "confidence": x.confidence,
                    "score": c.map(|c| c.score),
                    "safety": node.map_or("unknown", |n| self.safety(s, n, &x.path)),
                })
            })
            .collect();
        json!({"items": items, "listed": freed.listed + small, "frees": freed.frees + small, "offer": self.offer(s, &nodes, freed)})
    }

    /// Packages in projects and in the stores share their blocks. When only one side is
    /// in the delete area, says what adding the other would free.
    fn offer(&self, s: &Scan, staged: &[u32], freed: Freed) -> Option<Value> {
        if staged.is_empty() {
            return None;
        }
        let keeps = self.saved.lock().unwrap().keeps.clone();
        for (group, label) in [
            ("stores", "the package stores"),
            ("dependencies", "the unused project dependencies"),
        ] {
            let add: Vec<&Candidate> = s
                .candidates
                .iter()
                .filter(|c| c.group == group && c.suggested && !s.tree.node(c.node).removed())
                .filter(|c| {
                    !staged
                        .iter()
                        .any(|&n| c.node >= n && c.node < s.tree.node(n).end)
                })
                .filter(|c| !keeps.iter().any(|k| overlaps(&c.path, &k.path)))
                .collect();
            let nodes: Vec<u32> = add.iter().map(|c| c.node).collect();
            let alone = s.tree.freed(&nodes).frees;
            let both = s.tree.freed(&[staged, &nodes].concat()).frees;
            if both > freed.frees + alone + (100 << 20) {
                return Some(
                    json!({"label": label, "frees": both, "paths": add.iter().map(|c| &c.path).collect::<Vec<_>>()}),
                );
            }
        }
        None
    }

    fn prepare(&self, path: &str) -> Result<Staged, String> {
        let real = remove::resolve(path).map_err(|e| format!("{path}: {e}"))?;
        let identity = remove::identity(&real).map_err(|e| format!("{path}: {e}"))?;
        let scan = self.scan.read().unwrap();
        let s = scan.as_ref().ok_or("Scan first")?;
        let node = s.tree.find(&real);
        // Using the scan's own path keeps upper and lower case consistent.
        let path = node.map_or(real, |n| s.tree.path(n));
        if node.is_none() && identity.is_dir {
            return Err(format!(
                "{path} isn't in the current scan. Scan its folder first"
            ));
        }
        if let Guard::Locked(why) = self.protection.check(&path, node.map(|n| (&s.tree, n))) {
            return Err(format!("{path}: {why}"));
        }
        if remove::is_restricted(&path) {
            return Err(format!("{path}: macOS protects this item"));
        }
        if volumes::holds_mount(&path) {
            return Err(format!("{path}: another drive is mounted inside"));
        }
        let small_size = if node.is_none() {
            use std::os::unix::fs::MetadataExt;
            fs::symlink_metadata(&path).map_or(0, |m| m.blocks() * 512)
        } else {
            0
        };
        Ok(Staged {
            path,
            identity,
            small_size,
            agent: None,
            reason: None,
            confidence: None,
        })
    }

    fn insert(&self, items: Vec<Staged>) {
        self.edit(|saved| {
            for item in items {
                if saved.staged.iter().any(|x| is_within(&item.path, &x.path)) {
                    continue;
                }
                saved.staged.retain(|x| !is_within(&x.path, &item.path));
                saved.staged.push(item);
            }
        });
    }

    /// Adds what it can and reports the rest.
    pub fn stage(&self, paths: &[String]) -> Reply {
        let (mut ready, mut refused) = (Vec::new(), Vec::new());
        for p in paths {
            match self.prepare(p) {
                Ok(x) => ready.push(x),
                Err(e) => refused.push(e),
            }
        }
        let added = ready.len();
        self.insert(ready);
        Ok(json!({"added": added, "refused": refused}))
    }

    pub fn unstage(&self, paths: &[String]) -> Reply {
        self.edit(|s| s.staged.retain(|x| !paths.contains(&x.path)));
        Ok(json!({}))
    }

    /// Looks at one item right now: protection, use, and unsaved git work.
    fn check(&self, path: &str, usage: &Usage) -> Check {
        let scan = self.scan.read().unwrap();
        let s = scan.as_ref();
        let node = s.and_then(|s| s.tree.find(path));
        let candidate = s.zip(node).and_then(|(s, n)| candidate_for(s, n));
        let mut check = Check {
            path: path.to_string(),
            listed: s.zip(node).map_or(0, |(s, n)| s.tree.node(n).alloc),
            locked: None,
            warnings: Vec::new(),
            note: candidate
                .is_none()
                .then(|| "No safety rule recognizes this item".to_string()),
            admin: remove::needs_admin(path),
        };
        match self
            .protection
            .check(path, s.zip(node).map(|(s, n)| (&s.tree, n)))
        {
            Guard::Locked(why) => check.locked = Some(why),
            Guard::Protected(why) => check.warnings.push(Warning {
                code: "protected",
                text: why,
            }),
            Guard::Open => {}
        }
        if remove::is_restricted(path) {
            check.locked = Some("macOS protects this item".into());
        }
        if volumes::holds_mount(path) {
            check.locked = Some("Another drive is mounted inside".into());
        }
        let project = candidate.and_then(|c| c.project.as_deref());
        if let Some(who) = usage
            .user_of(path)
            .or_else(|| project.and_then(|p| usage.user_of(p)))
        {
            check.warnings.push(Warning {
                code: "in_use",
                text: format!("In use by {who}"),
            });
        }
        if let Some(text) = s
            .zip(node)
            .and_then(|(s, n)| unsaved_work(s, n, &self.home, candidate))
        {
            check.warnings.push(Warning {
                code: "unsaved",
                text,
            });
        }
        check
    }

    /// Checks everything in the delete area, for the confirmation window.
    pub fn review(&self) -> Reply {
        let usage = self.usage(true);
        let paths: Vec<String> = self
            .saved
            .lock()
            .unwrap()
            .staged
            .iter()
            .map(|x| x.path.clone())
            .collect();
        let checks = rules::in_parallel(&paths, |p| self.check(p, &usage));
        Ok(json!(checks))
    }

    /// Deletes only `items`, which the user saw and confirmed. Anything an agent
    /// added since then stays in the delete area.
    pub fn delete(
        self: &Arc<Self>,
        mode: &str,
        items: Vec<Confirmed>,
        destination: Option<String>,
    ) -> Reply {
        if !["trash", "permanent", "move"].contains(&mode)
            || (mode == "move" && destination.is_none())
        {
            return Err("Unknown way to delete".into());
        }
        if self.progress.lock().unwrap().is_some() {
            return Err("Wait until the scan finishes".into());
        }
        if self.analyzing.load(Ordering::Relaxed) {
            return Err("Wait until the safety check finishes".into());
        }
        let staged = self.saved.lock().unwrap().staged.clone();
        let work: Vec<(Staged, Confirmed)> = items
            .into_iter()
            .filter_map(|c| {
                staged
                    .iter()
                    .find(|x| x.path == c.path)
                    .cloned()
                    .map(|x| (x, c))
            })
            .collect();
        if work.is_empty() {
            return Err("Nothing to delete".into());
        }
        {
            let mut job = self.job.lock().unwrap();
            if job.as_ref().is_some_and(|j| j.running) {
                return Err("A deletion is already running".into());
            }
            let free = self.free_space();
            *job = Some(Job {
                mode: mode.to_string(),
                running: true,
                total: work.len(),
                free_before: free,
                free_after: free,
                ..Job::default()
            });
        }
        self.changed();
        let (me, mode) = (self.clone(), mode.to_string());
        std::thread::spawn(move || {
            me.run_job(&mode, work, destination);
            me.refresh_volume();
            {
                let mut job = me.job.lock().unwrap();
                let job = job.as_mut().unwrap();
                job.running = false;
                job.current = None;
                job.free_after = me.free_space();
            }
            me.changed();
            me.save_scan();
        });
        Ok(json!({"started": true}))
    }

    fn refresh_volume(&self) {
        if let Some(s) = self.scan.write().unwrap().as_mut()
            && let Some(v) = volumes::list().into_iter().find(|v| v.path == s.tree.root)
        {
            s.volume_used = v.used;
        }
    }

    pub fn is_deleting(&self) -> bool {
        self.job.lock().unwrap().as_ref().is_some_and(|j| j.running)
    }

    fn free_space(&self) -> u64 {
        let root = self
            .scan
            .read()
            .unwrap()
            .as_ref()
            .map_or(DATA_VOLUME.into(), |s| s.tree.root.clone());
        volumes::free_space(&root)
    }

    fn run_job(&self, mode: &str, work: Vec<(Staged, Confirmed)>, destination: Option<String>) {
        let usage = self.usage(true);
        let mut admin: Vec<Staged> = Vec::new();
        for (item, confirmed) in work {
            self.job.lock().unwrap().as_mut().unwrap().current = Some(item.path.clone());
            self.changed();
            let check = self.check(&item.path, &usage);
            if let Err(e) = self.recheck(&item, &check, &confirmed) {
                self.finish(&item, mode, Err(e));
                continue;
            }
            if check.admin {
                if mode == "permanent" {
                    admin.push(item);
                } else {
                    self.finish(
                        &item,
                        mode,
                        Err("Needs an admin password. Use Delete permanently".into()),
                    );
                }
                continue;
            }
            let result = match mode {
                "trash" if is_within(&item.path, &format!("{}/.Trash", self.home)) => {
                    Err("Already in the Trash. Use Delete permanently".into())
                }
                "trash" => remove::to_trash(&item.path),
                "move" => {
                    let to = destination.as_deref().unwrap();
                    remove::copy_to_drive(
                        &item.path,
                        to,
                        check.listed.max(item.small_size),
                        volumes::free_space(to),
                    )
                    .and_then(|_| self.same_file(&item))
                    .and_then(|()| remove::permanently(&item.path))
                }
                _ => remove::permanently(&item.path),
            };
            self.finish(&item, mode, result);
        }
        if !admin.is_empty() {
            let still: Vec<Staged> = admin
                .into_iter()
                .filter(|x| match self.same_file(x) {
                    Ok(()) => true,
                    Err(e) => {
                        self.finish(x, mode, Err(e));
                        false
                    }
                })
                .collect();
            let paths: Vec<String> = still.iter().map(|x| x.path.clone()).collect();
            let result = if paths.is_empty() {
                Ok(())
            } else {
                remove::as_admin(&paths)
            };
            for x in &still {
                let gone = fs::symlink_metadata(&x.path).is_err();
                self.finish(
                    x,
                    mode,
                    if gone {
                        Ok(())
                    } else {
                        Err(result.clone().err().unwrap_or("It is still there".into()))
                    },
                );
            }
        }
    }

    fn same_file(&self, item: &Staged) -> Result<(), String> {
        let real = remove::resolve(&item.path).map_err(|e| e.to_string())?;
        let same = remove::identity(&real).map_err(|e| e.to_string())? == item.identity;
        if same && real.eq_ignore_ascii_case(&item.path) {
            Ok(())
        } else {
            Err("Skipped. A different item is at this path now".into())
        }
    }

    fn recheck(&self, item: &Staged, check: &Check, confirmed: &Confirmed) -> Result<(), String> {
        self.same_file(item)?;
        if let Some(why) = &check.locked {
            return Err(format!("Skipped. {why}"));
        }
        match check
            .warnings
            .iter()
            .find(|w| !confirmed.accepted.iter().any(|a| a == w.code))
        {
            Some(w) => Err(format!("Skipped. {}", w.text)),
            None => Ok(()),
        }
    }

    fn finish(&self, item: &Staged, mode: &str, result: Result<(), String>) {
        let ok = result.is_ok();
        let mut size = item.small_size;
        if ok {
            if let Some(s) = self.scan.write().unwrap().as_mut()
                && let Some(n) = s.tree.find(&item.path)
            {
                size = s.tree.node(n).alloc;
                let before = s.tree.unique_bytes();
                s.tree.remove(n);
                if mode == "trash" {
                    s.trashed += before - s.tree.unique_bytes();
                }
            }
            let entry = json!({"time": now(), "path": item.path, "size": size, "mode": mode, "addedBy": item.agent.as_deref().unwrap_or("you"), "reason": item.reason});
            let log = fs::File::options()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(self.data_dir.join("history.jsonl"));
            if log.and_then(|mut f| writeln!(f, "{entry}")).is_err() {
                *self.last_error.lock().unwrap() = Some("Couldn't write to the history".into());
            }
            self.edit(|s| {
                s.staged.retain(|x| x.path != item.path);
                s.opinions.retain(|p, _| !is_within(p, &item.path));
            });
        }
        if let Some(job) = self.job.lock().unwrap().as_mut() {
            job.results.push(Outcome {
                path: item.path.clone(),
                ok,
                message: result.err(),
            });
        }
        self.changed();
    }

    pub fn dismiss_job(&self) -> Reply {
        let mut job = self.job.lock().unwrap();
        if job.as_ref().is_some_and(|j| !j.running) {
            *job = None;
        }
        drop(job);
        self.changed();
        Ok(json!({}))
    }

    pub fn history(&self) -> Reply {
        let text = fs::read_to_string(self.data_dir.join("history.jsonl")).unwrap_or_default();
        Ok(json!(
            text.lines()
                .rev()
                .take(500)
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .collect::<Vec<_>>()
        ))
    }

    // ---- Keep list and settings ----

    pub fn keep(&self, path: &str, reason: &str) -> Reply {
        self.edit(|s| {
            s.keeps.retain(|k| k.path != path);
            s.keeps.push(Keep {
                path: path.into(),
                reason: reason.into(),
            });
            s.staged.retain(|x| !overlaps(&x.path, path));
        });
        Ok(json!({}))
    }

    pub fn unkeep(&self, path: &str) -> Reply {
        self.edit(|s| s.keeps.retain(|k| k.path != path));
        Ok(json!({}))
    }

    pub fn keeps(&self) -> Vec<Keep> {
        self.saved.lock().unwrap().keeps.clone()
    }

    pub fn agent_enabled(&self) -> bool {
        self.saved.lock().unwrap().agent_enabled
    }

    pub fn log_agent(&self, agent: &str, text: String) {
        {
            let mut events = self.events.lock().unwrap();
            events.push(AgentEvent {
                time: now(),
                agent: agent.into(),
                text,
            });
            let extra = events.len().saturating_sub(200);
            events.drain(..extra);
        }
        self.changed();
    }

    // ---- Agent ----

    /// Stricter than the user's own path: no warning can be waved through.
    pub fn stage_for_agent(
        &self,
        agent: &str,
        path: &str,
        reason: &str,
        confidence: &str,
    ) -> Result<Staged, String> {
        let mut item = self.prepare(path)?;
        if let Some(k) = self.keeps().iter().find(|k| overlaps(&item.path, &k.path)) {
            return Err(format!(
                "The user wants to keep {}. Reason: {}",
                k.path,
                if k.reason.is_empty() {
                    "none given"
                } else {
                    &k.reason
                }
            ));
        }
        if item.path.contains(".app/") {
            return Err("Part of an app. Removing it would break the app".into());
        }
        let check = self.check(&item.path, &self.usage(false));
        if let Some(why) = check.locked {
            return Err(why);
        }
        if let Some(w) = check.warnings.first() {
            return Err(format!("{}. Only the user can add this item", w.text));
        }
        item.agent = Some(agent.into());
        item.reason = Some(reason.into());
        item.confidence = Some(confidence.into());
        self.insert(vec![item.clone()]);
        Ok(item)
    }

    pub fn unstage_for_agent(&self, path: &str) -> Reply {
        let removed = self.edit(|s| {
            let before = s.staged.len();
            s.staged.retain(|x| x.path != path || x.agent.is_none());
            before != s.staged.len()
        });
        if removed {
            Ok(json!({"removed": path}))
        } else {
            Err("No agent added that item, so only the user can remove it".into())
        }
    }

    pub fn add_opinion(&self, path: &str, opinion: Opinion) -> Reply {
        let path = self.with_scan(|s| {
            s.tree
                .find(path)
                .map(|n| s.tree.path(n))
                .ok_or("That path isn't in the scan".into())
        })?;
        self.edit(|s| s.opinions.insert(path, opinion));
        Ok(json!({}))
    }

    pub fn guard(&self, path: &str) -> Guard {
        self.protection.check_path(path)
    }

    /// Entry point for the window.
    pub fn call(self: &Arc<Self>, method: &str, p: Value) -> Reply {
        let text = |key: &str| {
            p[key]
                .as_str()
                .map(str::to_string)
                .ok_or(format!("Missing {key}"))
        };
        let paths = || -> Result<Vec<String>, String> {
            serde_json::from_value(p["paths"].clone()).map_err(|e| e.to_string())
        };
        match method {
            "status" => Ok(self.status()),
            "volumes" => Ok(json!(volumes::list())),
            "start_scan" => self.start_scan(&text("path")?),
            "cancel_scan" => {
                if let Some((_, p)) = self.progress.lock().unwrap().as_ref() {
                    p.cancel.store(true, Ordering::Relaxed);
                }
                Ok(json!({}))
            }
            "chart" => self.chart(&text("path")?, p["depth"].as_u64().unwrap_or(5) as usize),
            "list" => self.list(&text("path")?),
            "item" => self.item(&text("path")?),
            "search" => self.search(&text("query")?, 100),
            "suggestions" => self.suggestions(),
            "staged" => Ok(self.staged()),
            "stage" => self.stage(&paths()?),
            "unstage" => self.unstage(&paths()?),
            "review" => self.review(),
            "delete" => {
                let items =
                    serde_json::from_value(p["items"].clone()).map_err(|e| e.to_string())?;
                self.delete(
                    &text("mode")?,
                    items,
                    p["destination"].as_str().map(str::to_string),
                )
            }
            "dismiss_job" => self.dismiss_job(),
            "history" => self.history(),
            "keeps" => Ok(json!(self.keeps())),
            "keep" => self.keep(&text("path")?, p["reason"].as_str().unwrap_or("")),
            "unkeep" => self.unkeep(&text("path")?),
            "set_agent" => {
                let on = p["enabled"].as_bool().ok_or("Missing enabled")?;
                self.edit(|s| s.agent_enabled = on);
                Ok(json!({}))
            }
            _ => Err(format!("Unknown request {method}")),
        }
    }
}

fn candidate_for(s: &Scan, node: u32) -> Option<&Candidate> {
    let after = s.candidates.partition_point(|c| c.node <= node);
    // Candidates can nest, such as node_modules in a worktree. The innermost match wins.
    s.candidates[..after].iter().rev().find(|c| node < c.end)
}

/// Bytes inside a folder that the rules call safe or worth a review.
fn band_bytes(s: &Scan, node: u32) -> (u64, u64) {
    let end = s.tree.node(node).end;
    let from = s.candidates.partition_point(|c| c.node < node);
    let (mut safe, mut review, mut past) = (0, 0, 0);
    for c in s.candidates[from..].iter().take_while(|c| c.node < end) {
        if c.node < past || s.tree.node(c.node).removed() {
            continue;
        }
        past = c.end;
        match c.band {
            Band::Safe => safe += s.tree.node(c.node).alloc,
            Band::Review => review += s.tree.node(c.node).alloc,
            Band::Unknown => {}
        }
    }
    (safe, review)
}

fn hidden_parts(s: &Scan) -> Vec<(&'static str, u64, &'static str)> {
    // For a single folder there is nothing to compare with.
    if s.volume_used == 0 {
        return Vec::new();
    }
    let hidden = s
        .volume_used
        .saturating_sub(s.tree.unique_bytes() + s.trashed);
    let about_hidden = if s.tree.root == DATA_VOLUME {
        "Used space that macOS lets no app list, such as Apple Intelligence models, the Spotlight index and snapshots, plus file system overhead."
    } else {
        "Space the file system itself uses, such as folder tables and snapshots."
    };
    [
        ("macOS and other volumes", s.others_used, "The system itself, recovery files and virtual memory. They share this drive but can't be deleted."),
        ("Hidden space", hidden, about_hidden),
        ("Moved to Trash", s.trashed, "Still takes up space until you empty the Trash."),
    ]
    .into_iter()
    .filter(|(_, size, _)| *size > 50 << 20)
    .collect()
}

fn unsaved_work(s: &Scan, node: u32, home: &str, candidate: Option<&Candidate>) -> Option<String> {
    let t = &s.tree;
    // Downloaded packages and caches can contain repositories that nobody works in.
    if candidate.is_some_and(|c| !matches!(c.group, "worktrees" | "leftovers" | "builds" | "trash"))
    {
        return None;
    }
    let mut repos = Vec::new();
    t.walk(node, |i| {
        if t.node(i).is_dir() && t.node(i).markers & marker::GIT != 0 {
            repos.push(t.path(i));
        }
        !matches!(t.name(i), "node_modules" | ".git")
    });
    if repos.is_empty() {
        let repo = rules::repo_of(t, node, t.find(home).unwrap_or(0))?;
        let (dir, path) = (t.path(repo), t.path(node));
        return match git::changed_below(&dir, &path) {
            Some(0) => None,
            Some(n) => Some(format!(
                "{n} uncommitted {} inside",
                if n == 1 { "file" } else { "files" }
            )),
            None => Some("Git couldn't check it for unsaved work".into()),
        };
    }
    let found = rules::in_parallel(&repos, |r| match git::inspect(r) {
        Some(state) => state.unsaved(),
        None => Some("git couldn't check it".into()),
    });
    let bad: Vec<(String, String)> = repos
        .iter()
        .cloned()
        .zip(found)
        .filter_map(|(r, w)| Some((r, w?)))
        .collect();
    let (first, why) = bad.first()?;
    let name = first.rsplit('/').next().unwrap_or(first);
    Some(match bad.len() {
        1 => format!("Unsaved work in {name}: {why}"),
        n => format!("Unsaved work in {n} repositories, such as {name}: {why}"),
    })
}

fn last_opened(path: &str) -> Option<String> {
    let out = crate::usage::run(
        "/usr/bin/mdls",
        &["-raw", "-name", "kMDItemLastUsedDate", path],
    );
    (out.len() >= 10 && out.starts_with("20")).then(|| out[..10].to_string())
}

pub fn has_full_disk_access() -> bool {
    fs::File::open("/Library/Application Support/com.apple.TCC/TCC.db").is_ok()
}
