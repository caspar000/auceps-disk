//! Finds deletable items and scores how safe it is to delete them.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use serde::Serialize;

use crate::apps::Apps;
use crate::git::{self, RepoState};
use crate::protect::{Guard, Protection, is_within};
use crate::tree::{Tree, marker};
use crate::usage::Usage;

pub const DAY: u32 = 86_400;
/// Things a tool can recreate count as unused after 30 days, the rest after 90.
pub const IDLE_RECREATED: u32 = 30;
pub const IDLE_OTHER: u32 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Safe,
    Review,
    Unknown,
}

pub fn band(score: i32) -> Band {
    match score {
        80.. => Band::Safe,
        40..80 => Band::Review,
        _ => Band::Unknown,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub text: String,
    pub points: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    #[serde(skip)]
    pub node: u32,
    #[serde(skip)]
    pub end: u32,
    pub path: String,
    pub group: &'static str,
    pub label: String,
    /// What it takes to get the item back.
    pub restore: String,
    pub score: i32,
    pub band: Band,
    pub evidence: Vec<Evidence>,
    /// Shown in the suggestions list, not only when someone looks at the item.
    pub suggested: bool,
    pub in_use: Option<String>,
    pub last_used: Option<u32>,
    /// The project it belongs to. Use of the project counts as use of the item.
    #[serde(skip)]
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub about: &'static str,
}

pub const GROUPS: &[Group] = &[
    Group {
        id: "dependencies",
        title: "Unused project dependencies",
        about: "Installed packages in projects without changes for 30 days. The install command brings them back.",
    },
    Group {
        id: "builds",
        title: "Unused build output",
        about: "Files a build creates, in projects without changes for 30 days.",
    },
    Group {
        id: "stores",
        title: "Package stores",
        about: "Downloaded packages kept for later installs. The next install downloads them again.",
    },
    Group {
        id: "tool-caches",
        title: "Developer tool caches",
        about: "Downloads and working files that tools fetch again when needed.",
    },
    Group {
        id: "app-caches",
        title: "App caches",
        about: "Temporary files that apps rebuild. Quit the app first.",
    },
    Group {
        id: "updates",
        title: "Old update downloads",
        about: "Installers left over after an app updated itself.",
    },
    Group {
        id: "logs",
        title: "Logs",
        about: "Records of past activity, useful only for finding problems.",
    },
    Group {
        id: "trash",
        title: "Trash",
        about: "Things you already threw away. They still take up space.",
    },
    Group {
        id: "worktrees",
        title: "Idle git worktrees",
        about: "Extra copies of a repository with nothing uncommitted, unpushed or stashed.",
    },
    Group {
        id: "leftovers",
        title: "Data from removed apps",
        about: "No installed app matches these folders. They can hold old settings, saves and logins.",
    },
    Group {
        id: "installers",
        title: "Old installers",
        about: "Disk images and packages in Downloads and Desktop, untouched for 90 days.",
    },
    Group {
        id: "simulators",
        title: "Simulator files",
        about: "Simulated iPhones and iPads for app development.",
    },
];

struct Known {
    path: &'static str,
    label: &'static str,
    group: &'static str,
}
const fn known(path: &'static str, label: &'static str, group: &'static str) -> Known {
    Known { path, label, group }
}

/// Folders whose tools document them as disposable. Paths are inside the home folder.
const KNOWN: &[Known] = &[
    known("Library/pnpm/store", "pnpm store", "stores"),
    known(".local/share/pnpm/store", "pnpm store", "stores"),
    known(".pnpm-store", "pnpm store", "stores"),
    known("Library/Caches/pnpm", "pnpm cache", "stores"),
    known(".cache/pnpm", "pnpm cache", "stores"),
    known(".bun/install/cache", "Bun cache", "stores"),
    known("Library/Caches/bun", "Bun cache", "stores"),
    known(".cache/.bun", "Bun cache", "stores"),
    known(".npm/_cacache", "npm cache", "stores"),
    known(".npm/_npx", "npx downloads", "stores"),
    known(".cache/npm", "npm cache", "stores"),
    known("Library/Caches/Yarn", "Yarn cache", "stores"),
    known(".yarn/berry/cache", "Yarn cache", "stores"),
    known(
        "Library/Caches/Homebrew",
        "Homebrew downloads",
        "tool-caches",
    ),
    known(
        "Library/Caches/ms-playwright",
        "Playwright browsers",
        "tool-caches",
    ),
    known(".cache/puppeteer", "Puppeteer browsers", "tool-caches"),
    known("Library/Caches/pip", "pip cache", "tool-caches"),
    known(".cache/uv", "uv cache", "tool-caches"),
    known("Library/Caches/uv", "uv cache", "tool-caches"),
    known(".cache/pre-commit", "pre-commit cache", "tool-caches"),
    known("Library/Caches/pypoetry", "Poetry cache", "tool-caches"),
    known(".cargo/registry", "Cargo downloads", "tool-caches"),
    known(".cargo/git", "Cargo git downloads", "tool-caches"),
    known("go/pkg/mod", "Go modules", "tool-caches"),
    known("Library/Caches/go-build", "Go build cache", "tool-caches"),
    known(
        "Library/Caches/golangci-lint",
        "golangci-lint cache",
        "tool-caches",
    ),
    known(".gradle/caches", "Gradle cache", "tool-caches"),
    known(".local/share/gradle/caches", "Gradle cache", "tool-caches"),
    known("Library/Caches/composer", "Composer cache", "tool-caches"),
    known("Library/Caches/CocoaPods", "CocoaPods cache", "tool-caches"),
    known(
        "Library/Caches/org.swift.swiftpm",
        "Swift package cache",
        "tool-caches",
    ),
    known("Library/Caches/node-gyp", "node-gyp headers", "tool-caches"),
    known(
        "Library/Caches/typescript",
        "TypeScript cache",
        "tool-caches",
    ),
    known(
        "Library/Caches/electron",
        "Electron downloads",
        "tool-caches",
    ),
    known(
        "Library/Caches/electron-builder",
        "Electron Builder downloads",
        "tool-caches",
    ),
    known("Library/Caches/deno", "Deno cache", "tool-caches"),
    known("Library/Caches/Cypress", "Cypress downloads", "tool-caches"),
    known(
        "Library/Caches/JetBrains",
        "JetBrains caches",
        "tool-caches",
    ),
    known("Library/Caches/vscode-cpptools", "C++ index", "tool-caches"),
    known(
        "Library/Developer/Xcode/DerivedData",
        "Xcode build output",
        "tool-caches",
    ),
    known(
        "Library/Developer/Xcode/iOS DeviceSupport",
        "iPhone debug files",
        "tool-caches",
    ),
    known(
        "Library/Developer/CoreSimulator/Caches",
        "Simulator caches",
        "simulators",
    ),
];

/// Cache folders that Chromium-based apps keep inside their data folder.
const CHROMIUM_CACHES: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "CachedData",
    "CachedExtensionVSIXs",
    "DawnCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "ShaderCache",
    "component_crx_cache",
];

/// macOS services with folders in Application Support that look like removed apps.
const NOT_APPS: &[&str] = &[
    "animoji",
    "callhistorydb",
    "callhistorytransactions",
    "clouddocs",
    "contactsd",
    "crashreporter",
    "differentialprivacy",
    "diskimages",
    "dock",
    "facetime",
    "familycircled",
    "fileprovider",
    "icdd",
    "identityservicesd",
    "knowledge",
    "locationaccessstored",
    "networkserviceproxy",
    "siriinferenced",
    "stickersd",
    "syncservices",
    "tipsd",
    "transparencyd",
    "videosubscriptionsd",
    "accessibility",
    "homeenergyd",
    "privatecloudcomputed",
    "default.store",
    "caches",
    "geoservices",
    "metadata",
    "systempreferences",
    "sirientitycache",
    "passkit",
    "siritts",
    "familycircle",
    "cloudkit",
];

fn days_ago(now: u32, then: u32) -> u32 {
    now.saturating_sub(then) / DAY
}

fn age(now: u32, then: u32) -> String {
    match days_ago(now, then) {
        0 => "today".into(),
        1 => "yesterday".into(),
        d if d < 60 => format!("{d} days ago"),
        d if d < 730 => format!("{} months ago", d / 30),
        d => format!("{} years ago", d / 365),
    }
}

struct Draft {
    node: u32,
    group: &'static str,
    label: String,
    restore: String,
    evidence: Vec<Evidence>,
    /// Highest score this kind of item can reach.
    cap: i32,
    /// Days without use needed before it is suggested. `None` suggests it regardless.
    idle: Option<u32>,
    last_used: Option<u32>,
    project: Option<u32>,
}

impl Draft {
    fn new(
        node: u32,
        group: &'static str,
        label: impl Into<String>,
        restore: impl Into<String>,
        points: i32,
        why: &str,
    ) -> Draft {
        Draft {
            node,
            group,
            label: label.into(),
            restore: restore.into(),
            evidence: vec![Evidence {
                text: why.into(),
                points,
            }],
            cap: 100,
            idle: None,
            last_used: None,
            project: None,
        }
    }
    fn because(mut self, points: i32, why: impl Into<String>) -> Draft {
        self.evidence.push(Evidence {
            text: why.into(),
            points,
        });
        self
    }
    fn cap(mut self, cap: i32) -> Draft {
        self.cap = cap;
        self
    }
    fn idle(mut self, days: u32, last_used: u32) -> Draft {
        self.idle = Some(days);
        self.last_used = (last_used > 0).then_some(last_used);
        self
    }
}

pub struct Context<'a> {
    pub home: &'a str,
    pub now: u32,
    pub protection: &'a Protection,
    pub usage: &'a Usage,
    pub apps: &'a Apps,
}

struct Finder<'a> {
    tree: &'a Tree,
    cx: &'a Context<'a>,
    home: u32,
    drafts: Vec<Draft>,
}

impl Finder<'_> {
    /// The closest folder above `i` that holds a git repository, not counting the home folder.
    fn repo_of(&self, i: u32) -> Option<u32> {
        repo_of(self.tree, i, self.home)
    }

    fn any_above(&self, mut i: u32, top: u32, markers: u32) -> bool {
        loop {
            if self.tree.node(i).markers & markers != 0 {
                return true;
            }
            if i == top || i == 0 {
                return false;
            }
            i = self.tree.node(i).parent;
        }
    }

    /// Dependency and build folders inside projects.
    fn project_folder(&self, i: u32, name: &str) -> Option<Draft> {
        let parent = self.tree.node(i).parent;
        let (own, near) = (self.tree.node(i).markers, self.tree.node(parent).markers);
        let js = near & (marker::PACKAGE_JSON | marker::JS_LOCK) != 0;
        let root = self.repo_of(i).unwrap_or(parent);
        let proven = |group, label: &str, restore: &str, why: &str| {
            Some(Draft::new(i, group, label, restore, 60, why))
        };
        let unproven = |group, label: &str, restore: &str, why: &str| {
            Some(Draft::new(i, group, label, restore, 35, why).cap(79))
        };
        match name {
            "node_modules" if js => {
                if self.any_above(parent, root, marker::JS_LOCK) {
                    proven(
                        "dependencies",
                        "Installed packages",
                        "Run the project's install command",
                        "A lockfile lists the exact packages",
                    )
                } else {
                    unproven(
                        "dependencies",
                        "Installed packages",
                        "Run the project's install command",
                        "No lockfile, so versions may differ next time",
                    )
                }
            }
            "target" if near & marker::CARGO_TOML != 0 => {
                if own & marker::CACHEDIR_TAG != 0 {
                    proven(
                        "builds",
                        "Rust build output",
                        "Run cargo build",
                        "Cargo marked this folder as a cache",
                    )
                } else {
                    unproven(
                        "builds",
                        "Rust build output",
                        "Run cargo build",
                        "Next to Cargo.toml, but not marked as a cache",
                    )
                }
            }
            "target" if near & marker::POM_XML != 0 => unproven(
                "builds",
                "Maven output",
                "Run the Maven build",
                "Can hold test reports a build doesn't bring back",
            ),
            ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".parcel-cache" | ".angular"
            | ".output" | ".vite" | ".astro"
                if js =>
            {
                proven(
                    "builds",
                    "Framework cache",
                    "Run the project's build",
                    "The build tool creates this folder",
                )
            }
            "dist" | "build" | "out" if js => unproven(
                "builds",
                "Build output",
                "Run the project's build",
                "Named like build output",
            ),
            ".gradle" | "build" if near & marker::GRADLE != 0 => unproven(
                "builds",
                "Gradle output",
                "Run the Gradle build",
                "Named like Gradle output",
            ),
            "Pods" if near & marker::PODFILE_LOCK != 0 => proven(
                "dependencies",
                "CocoaPods packages",
                "Run pod install",
                "Podfile.lock lists the exact packages",
            ),
            ".godot" if near & marker::GODOT != 0 => proven(
                "builds",
                "Godot import cache",
                "Open the project in Godot",
                "Godot creates this folder",
            ),
            _ if own & marker::PYVENV != 0 => {
                if near & marker::PY_PROJECT != 0 {
                    proven(
                        "dependencies",
                        "Python environment",
                        "Create the environment again",
                        "The project lists its packages",
                    )
                } else {
                    unproven(
                        "dependencies",
                        "Python environment",
                        "Create the environment again",
                        "No list of packages found beside it",
                    )
                }
            }
            _ if own & marker::CACHEDIR_TAG != 0 => proven(
                "builds",
                "Tagged cache",
                "The tool that made it",
                "Marked as a cache with CACHEDIR.TAG",
            ),
            _ => None,
        }
    }

    fn projects(&mut self) {
        let library = self.tree.child(self.home, "Library");
        let mut found = Vec::new();
        self.tree.walk(self.home, |i| {
            if i == self.home {
                return true;
            }
            let name = self.tree.name(i);
            if !self.tree.node(i).is_dir()
                || Some(i) == library
                || name == ".git"
                || name.ends_with(".app")
            {
                return false;
            }
            // Hidden folders in the home folder belong to tools, whose own
            // node_modules must stay. Repositories inside them are still projects.
            let Some(draft) = self.project_folder(i, name) else {
                return true;
            };
            if self.in_tool_folder(i) {
                return false;
            }
            found.push(draft);
            false
        });
        self.drafts.append(&mut found);
    }

    fn in_tool_folder(&self, i: u32) -> bool {
        if self.repo_of(i).is_some() {
            return false;
        }
        let mut at = i;
        while self.tree.node(at).parent != self.home {
            at = self.tree.node(at).parent;
        }
        self.tree.name(at).starts_with('.')
    }

    fn known(&mut self) {
        for k in KNOWN {
            let Some(i) = self.tree.find(&format!("{}/{}", self.cx.home, k.path)) else {
                continue;
            };
            self.drafts.push(Draft::new(
                i,
                k.group,
                k.label,
                "Downloaded or rebuilt when next needed",
                85,
                "The tool treats this folder as disposable",
            ));
        }
    }

    fn children_of(&self, rel: &str) -> Vec<u32> {
        self.tree
            .find(&format!("{}/{rel}", self.cx.home))
            .map(|i| self.tree.children(i).collect())
            .unwrap_or_default()
    }

    fn caches(&mut self) {
        for i in self.children_of("Library/Caches") {
            let name = self.tree.name(i);
            if name.starts_with("com.apple.") || NOT_APPS.contains(&name.to_lowercase().as_str()) {
                continue;
            }
            let draft = if name.ends_with(".ShipIt") || name.ends_with("-updater") {
                Draft::new(
                    i,
                    "updates",
                    name,
                    "Not needed again",
                    85,
                    "Update files that were already installed",
                )
            } else {
                Draft::new(
                    i,
                    "app-caches",
                    name,
                    "The app rebuilds it",
                    80,
                    "Apps must be able to rebuild anything in Caches",
                )
            };
            self.drafts.push(draft);
        }
        for i in self.children_of(".cache") {
            let last = self.tree.node(i).newest;
            self.drafts.push(
                Draft::new(
                    i,
                    "tool-caches",
                    self.tree.name(i),
                    "The tool rebuilds it",
                    60,
                    "Tools keep rebuildable files in .cache",
                )
                .idle(IDLE_RECREATED, last),
            );
        }
        for app in self.children_of("Library/Application Support") {
            let app_name = self.tree.name(app);
            let depth = |mut i: u32| {
                let mut d = 0;
                while i != app {
                    i = self.tree.node(i).parent;
                    d += 1;
                }
                d
            };
            let mut found = Vec::new();
            self.tree.walk(app, |i| {
                if !self.tree.node(i).is_dir() || depth(i) > 3 {
                    return false;
                }
                let is_cache = i != app && CHROMIUM_CACHES.contains(&self.tree.name(i));
                if is_cache {
                    found.push(i);
                }
                !is_cache
            });
            for i in found {
                let label = format!("{app_name}: {}", self.tree.name(i));
                self.drafts.push(Draft::new(
                    i,
                    "app-caches",
                    label,
                    "The app rebuilds it",
                    80,
                    "A cache folder that Chromium-based apps rebuild",
                ));
            }
        }
    }

    fn leftovers(&mut self) {
        for rel in [
            "Library/Application Support",
            "Library/Containers",
            "Library/HTTPStorages",
            "Library/WebKit",
        ] {
            for i in self.children_of(rel) {
                let (name, node) = (self.tree.name(i), self.tree.node(i));
                let lower = name.to_lowercase();
                if node.alloc < 20 << 20
                    || lower.contains("com.apple.")
                    || NOT_APPS.contains(&lower.as_str())
                    || self.cx.apps.owns(name)
                {
                    continue;
                }
                self.drafts.push(
                    Draft::new(
                        i,
                        "leftovers",
                        name,
                        "Can't be recreated. Old settings, saves and logins go too",
                        45,
                        "No installed app matches this name",
                    )
                    .cap(75)
                    .idle(IDLE_OTHER, node.newest),
                );
            }
        }
    }

    fn other(&mut self) {
        for i in self.children_of("Library/Logs") {
            self.drafts.push(Draft::new(
                i,
                "logs",
                self.tree.name(i),
                "New logs appear as needed",
                85,
                "Log files",
            ));
        }
        for i in self.children_of(".Trash") {
            self.drafts.push(Draft::new(
                i,
                "trash",
                self.tree.name(i),
                "Not recoverable",
                85,
                "You already moved this to the Trash",
            ));
        }
        for rel in ["Downloads", "Desktop"] {
            for i in self.children_of(rel) {
                let (name, node) = (self.tree.name(i), self.tree.node(i));
                let lower = name.to_lowercase();
                if !node.is_dir()
                    && [".dmg", ".pkg", ".xip", ".iso"]
                        .iter()
                        .any(|e| lower.ends_with(e))
                {
                    self.drafts.push(
                        Draft::new(
                            i,
                            "installers",
                            name,
                            "Download it again",
                            45,
                            "An installer, usually needed once",
                        )
                        .cap(79)
                        .idle(IDLE_OTHER, node.mtime),
                    );
                }
            }
        }
        if !self.cx.apps.has_xcode {
            for i in self.children_of("Library/Developer/CoreSimulator") {
                if self.tree.name(i) != "Caches" {
                    self.drafts.push(
                        Draft::new(
                            i,
                            "simulators",
                            format!("Simulator {}", self.tree.name(i)),
                            "Install Xcode again",
                            60,
                            "Xcode is not installed",
                        )
                        .cap(79),
                    );
                }
            }
        }
        // Homebrew leaves packages behind when it removes a Python version.
        if let Some(lib) = self.tree.find("/opt/homebrew/lib") {
            for i in self.tree.children(lib).collect::<Vec<_>>() {
                let name = self.tree.name(i);
                if let Some(version) = name.strip_prefix("python3.")
                    && self
                        .tree
                        .find(&format!("/opt/homebrew/Cellar/python@3.{version}"))
                        .is_none()
                {
                    self.drafts.push(
                        Draft::new(
                            i,
                            "leftovers",
                            format!("Packages for Python 3.{version}"),
                            "Install that Python version and its packages",
                            70,
                            "Homebrew no longer has this Python version",
                        )
                        .cap(79),
                    );
                }
            }
        }
    }

    fn worktrees(&self) -> Vec<u32> {
        let mut found = Vec::new();
        self.tree.walk(self.home, |i| {
            let n = self.tree.node(i);
            if n.is_dir()
                && i != self.home
                && n.markers & marker::GIT != 0
                && self.tree.child(i, ".git").is_none()
            {
                found.push(i);
            }
            n.is_dir() && !matches!(self.tree.name(i), "node_modules" | ".git" | "Library")
        });
        found.retain(|&i| git::is_worktree(&self.tree.path(i)));
        found
    }
}

pub fn repo_of(tree: &Tree, mut i: u32, home: u32) -> Option<u32> {
    while i != 0 && i != home {
        if tree.node(i).markers & marker::GIT != 0 {
            return Some(i);
        }
        i = tree.node(i).parent;
    }
    None
}

/// The newest source file of a project, ignoring installed packages and build output.
pub fn newest_source(tree: &Tree, project: u32) -> u32 {
    let mut newest = 0;
    tree.walk(project, |i| {
        let name = tree.name(i);
        let generated = i != project
            && (matches!(
                name,
                "node_modules"
                    | "target"
                    | "dist"
                    | "build"
                    | "out"
                    | ".git"
                    | "Pods"
                    | ".godot"
                    | ".gradle"
                    | ".output"
                    | "vendor"
            ) || matches!(
                name,
                ".next"
                    | ".nuxt"
                    | ".svelte-kit"
                    | ".turbo"
                    | ".parcel-cache"
                    | ".angular"
                    | ".vite"
                    | ".astro"
            ) || tree.node(i).markers & (marker::CACHEDIR_TAG | marker::PYVENV) != 0);
        if !generated {
            newest = newest.max(tree.node(i).mtime);
        }
        !generated
    });
    newest
}

pub fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..8.min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    out.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

struct ProjectFacts {
    last_commit: u32,
    ignored: Vec<String>,
}

pub fn analyze(tree: &Tree, cx: &Context) -> Vec<Candidate> {
    let mut f = Finder {
        tree,
        cx,
        home: tree.find(cx.home).unwrap_or(0),
        drafts: Vec::new(),
    };
    // Specific rules run first. The first draft for an item wins.
    f.known();
    f.caches();
    f.leftovers();
    f.other();
    f.projects();
    let worktrees = f.worktrees();

    // Ask git about every project once.
    let mut by_repo: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for d in f
        .drafts
        .iter_mut()
        .filter(|d| matches!(d.group, "dependencies" | "builds"))
    {
        let repo = repo_of(tree, d.node, f.home);
        d.project = Some(repo.unwrap_or(tree.node(d.node).parent));
        if let Some(repo) = repo {
            by_repo.entry(repo).or_default().push(tree.path(d.node));
        }
    }
    let repos: Vec<(u32, Vec<String>)> = by_repo.into_iter().collect();
    let facts: HashMap<u32, ProjectFacts> = in_parallel(&repos, |(repo, paths)| {
        let dir = tree.path(*repo);
        (
            *repo,
            ProjectFacts {
                last_commit: git::last_commit(&dir),
                ignored: git::ignored(&dir, paths),
            },
        )
    })
    .into_iter()
    .collect();
    let mut activity: HashMap<u32, u32> = HashMap::new();
    let mut drafts = std::mem::take(&mut f.drafts);
    for d in &mut drafts {
        let Some(project) = d.project else { continue };
        let source = *activity
            .entry(project)
            .or_insert_with(|| newest_source(tree, project));
        let fact = facts.get(&project);
        let last = source.max(fact.map_or(0, |f| f.last_commit));
        d.idle = Some(IDLE_RECREATED);
        d.last_used = (last > 0).then_some(last);
        if let Some(fact) = fact {
            if fact.ignored.contains(&tree.path(d.node)) {
                d.evidence.push(Evidence {
                    text: "Git ignores it".into(),
                    points: 15,
                });
            } else {
                d.evidence.push(Evidence {
                    text: "Git does not ignore it, so it may hold real files".into(),
                    points: -30,
                });
            }
        }
    }

    let states = in_parallel(&worktrees, |&i| (i, git::inspect(&tree.path(i))));
    for (i, state) in states {
        if let Some(draft) = state.and_then(|s| worktree_draft(tree, i, &s)) {
            drafts.push(draft);
        }
    }

    let mut taken = std::collections::HashSet::new();
    let mut out: Vec<Candidate> = drafts
        .into_iter()
        .filter(|d| tree.node(d.node).alloc >= 1 << 20 && taken.insert(d.node))
        .filter_map(|d| finish(tree, cx, d))
        .collect();
    out.sort_by_key(|c| c.node);
    out
}

fn worktree_draft(tree: &Tree, i: u32, state: &RepoState) -> Option<Draft> {
    if state.unsaved().is_some() || !state.worktree {
        return None;
    }
    let last = newest_source(tree, i).max(state.last_commit);
    let mut d = Draft::new(
        i,
        "worktrees",
        tree.name(i),
        "Create the worktree again with git",
        45,
        "Everything in it is committed and pushed",
    )
    .cap(79)
    .idle(IDLE_RECREATED, last);
    if let Some(first) = state.ignored_files.first() {
        let more = state.ignored_files.len() - 1;
        let text = if more > 0 {
            format!("Holds {first} and {more} more files that git doesn't track")
        } else {
            format!("Holds {first}, which git doesn't track")
        };
        d = d.because(-15, text);
    }
    d.project = Some(i);
    Some(d)
}

fn finish(tree: &Tree, cx: &Context, mut d: Draft) -> Option<Candidate> {
    let path = tree.path(d.node);
    if cx.protection.check_path(&path) != Guard::Open || cx.protection.is_personal(&path) {
        return None;
    }
    let mut is_idle = true;
    if let Some(days) = d.idle {
        match d.last_used {
            Some(last) => {
                is_idle = days_ago(cx.now, last) >= days;
                let what = if d.project.is_some() {
                    "Project last changed"
                } else {
                    "Last changed"
                };
                d.evidence.push(Evidence {
                    text: format!("{what} {}", age(cx.now, last)),
                    points: if is_idle { 25 } else { 0 },
                });
            }
            None => {
                is_idle = false;
                d.evidence.push(Evidence {
                    text: "No sign of when it was last used".into(),
                    points: 0,
                });
            }
        }
    }
    let project = d.project.map(|p| tree.path(p));
    let in_use = cx
        .usage
        .user_of(project.as_deref().unwrap_or(&path))
        .map(str::to_string);
    let mut score = d
        .evidence
        .iter()
        .map(|e| e.points)
        .sum::<i32>()
        .clamp(0, d.cap);
    if let Some(who) = &in_use {
        d.evidence.push(Evidence {
            text: format!("In use by {who}"),
            points: -score.max(30) + 30,
        });
        score = score.min(30);
    }
    Some(Candidate {
        node: d.node,
        end: tree.node(d.node).end,
        path,
        group: d.group,
        label: d.label,
        restore: d.restore,
        score,
        band: band(score),
        evidence: d.evidence,
        suggested: score >= 40 && is_idle,
        in_use,
        last_used: d.last_used,
        project,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Apps,
    Data,
    Developer,
    Caches,
    Media,
    Documents,
    System,
}

/// What an item is, for coloring the chart by type.
pub fn kind(tree: &Tree, home: &str, i: u32) -> Kind {
    let path = tree.path(i);
    let within = |p: &str| is_within(&path, p);
    if path.contains(".app/") || path.ends_with(".app") || within("/Applications") {
        return Kind::Apps;
    }
    if within("/opt") || within("/usr/local") || within("/Library/Developer") {
        return Kind::Developer;
    }
    if let Some(rel) = path.strip_prefix(home).and_then(|r| r.strip_prefix('/')) {
        let top = rel.split('/').next().unwrap_or("");
        let under = |p: &str| is_within(rel, p);
        if under("Library/Caches") || under(".cache") || under("Library/Logs") || under(".Trash") {
            return Kind::Caches;
        }
        if under("Library/Developer") || under("Library/pnpm") {
            return Kind::Developer;
        }
        if top == "Library" {
            return Kind::Data;
        }
        if matches!(top, "Movies" | "Music" | "Pictures") {
            return Kind::Media;
        }
        if top.starts_with('.')
            || matches!(
                top.to_lowercase().as_str(),
                "code"
                    | "projects"
                    | "project"
                    | "developer"
                    | "dev"
                    | "src"
                    | "repos"
                    | "git"
                    | "workspace"
                    | "go"
            )
        {
            return Kind::Developer;
        }
    } else if path == home || path == "/Users" || path == "/" {
        return Kind::Data;
    } else if tree.root == crate::tree::DATA_VOLUME && !within("/Users") {
        return Kind::System;
    }
    let mut at = i;
    while at != 0 {
        if tree.node(at).markers & marker::GIT != 0 {
            return Kind::Developer;
        }
        at = tree.node(at).parent;
    }
    // Judge an ordinary folder by the largest file along its largest branch.
    let mut leaf = i;
    while let Some(next) = tree.children(leaf).next() {
        leaf = next;
    }
    let extension = tree
        .name(leaf)
        .rsplit_once('.')
        .map_or(String::new(), |(_, e)| e.to_lowercase());
    match extension.as_str() {
        "mp4" | "mov" | "mkv" | "avi" | "m4v" | "webm" | "mp3" | "flac" | "wav" | "m4a"
        | "aiff" | "jpg" | "jpeg" | "png" | "heic" | "raw" | "psd" | "tiff" | "gif" => Kind::Media,
        _ => Kind::Documents,
    }
}
