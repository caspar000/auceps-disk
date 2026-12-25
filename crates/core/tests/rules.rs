//! Cases taken from a real cleanup, rebuilt with made-up names.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use auceps_core::apps::Apps;
use auceps_core::protect::Protection;
use auceps_core::rules::{Band, Candidate, Context, DAY, analyze};
use auceps_core::scan::{Progress, scan};
use auceps_core::usage::Usage;

const NOW: u32 = 1_800_000_000;

struct Home {
    _dir: tempfile::TempDir,
    root: PathBuf,
    usage: Usage,
    apps: Apps,
}

impl Home {
    fn new() -> Home {
        // The usual temporary folder is inside /private/var, which is locked.
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let root = dir.path().canonicalize().unwrap().join("me");
        fs::create_dir_all(&root).unwrap();
        Home {
            _dir: dir,
            root,
            usage: Usage::default(),
            apps: Apps::default(),
        }
    }
    fn file(&self, rel: &str, bytes: usize) {
        let p = self.root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![1u8; bytes]).unwrap();
    }
    fn git(&self, rel: &str, script: &str) {
        let ok = Command::new("/bin/sh")
            .arg("-ec")
            .arg(script)
            .current_dir(self.root.join(rel))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "{script}");
    }
    /// Gives every file the same age.
    fn age(&self, rel: &str, days: u32) {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((NOW - days * DAY) as u64);
        fn visit(p: &Path, t: std::time::SystemTime) {
            if p.is_dir() {
                fs::read_dir(p)
                    .unwrap()
                    .for_each(|e| visit(&e.unwrap().path(), t));
            } else if !p.is_symlink() {
                let f = fs::File::open(p).unwrap();
                f.set_modified(t).unwrap();
            }
        }
        visit(&self.root.join(rel), t);
    }
    fn analyze(&self) -> Vec<Candidate> {
        let home = self.root.to_str().unwrap();
        let tree = scan(home, &Progress::default()).unwrap().unwrap().0;
        let protection = Protection::new(home, "/nowhere");
        let cx = Context {
            home,
            now: NOW,
            protection: &protection,
            usage: &self.usage,
            apps: &self.apps,
        };
        analyze(&tree, &cx)
    }
    fn project(&self, rel: &str) {
        self.file(&format!("{rel}/package.json"), 10);
        self.file(&format!("{rel}/bun.lock"), 10);
        self.file(&format!("{rel}/src/index.ts"), 10);
        fs::write(
            self.root.join(rel).join(".gitignore"),
            "node_modules\ndist\ntarget\n.env\n",
        )
        .unwrap();
        self.git(rel, "git init -q; git config user.email t@t; git config user.name t; git add .; git commit -qm a");
        self.file(&format!("{rel}/node_modules/lib/index.js"), 2 << 20);
    }
}

fn get<'a>(all: &'a [Candidate], end: &str) -> &'a Candidate {
    all.iter()
        .find(|c| c.path.ends_with(end))
        .unwrap_or_else(|| panic!("no candidate for {end}"))
}

#[test]
fn idle_dependencies_are_safe_and_active_ones_are_not_suggested() {
    let h = Home::new();
    h.project("Code/old");
    h.project("Code/new");
    h.age("Code/old", 60);
    h.age("Code/new", 2);
    let all = h.analyze();
    let (old, new) = (get(&all, "old/node_modules"), get(&all, "new/node_modules"));
    assert_eq!((old.band, old.suggested), (Band::Safe, true));
    assert_eq!((new.band, new.suggested), (Band::Review, false));
}

#[test]
fn a_recent_install_does_not_make_an_idle_project_look_active() {
    let h = Home::new();
    h.project("Code/old");
    h.age("Code/old", 60);
    h.age("Code/old/node_modules", 1);
    assert!(get(&h.analyze(), "old/node_modules").suggested);
}

#[test]
fn an_idle_project_used_by_a_running_tool_is_not_suggested() {
    let mut h = Home::new();
    h.project("Code/render");
    h.age("Code/render", 60);
    h.usage.add(
        &format!("{}/Code/render/src/index.ts", h.root.display()),
        "Claude Code",
    );
    let all = h.analyze();
    let c = get(&all, "render/node_modules");
    assert_eq!(
        (c.band, c.suggested, c.in_use.as_deref()),
        (Band::Unknown, false, Some("Claude Code"))
    );
    assert_eq!(c.evidence.iter().map(|e| e.points).sum::<i32>(), c.score);
}

#[test]
fn a_target_folder_with_test_videos_is_not_safe() {
    let h = Home::new();
    h.file("Code/tests/pom.xml", 10);
    h.file("Code/tests/target/videos/run.mp4", 2 << 20);
    h.file("Code/rust/Cargo.toml", 10);
    h.file("Code/rust/target/CACHEDIR.TAG", 10);
    h.file("Code/rust/target/debug/app", 2 << 20);
    h.age("Code", 90);
    let all = h.analyze();
    assert_eq!(get(&all, "tests/target").band, Band::Review);
    assert_eq!(get(&all, "rust/target").band, Band::Safe);
}

#[test]
fn build_output_that_git_tracks_is_not_safe() {
    let h = Home::new();
    h.project("Code/site");
    h.file("Code/site/dist/app.js", 2 << 20);
    h.git("Code/site", "git add -f dist; git commit -qm b");
    fs::write(h.root.join("Code/site/.gitignore"), "node_modules\n").unwrap();
    h.age("Code/site", 90);
    assert_ne!(get(&h.analyze(), "site/dist").band, Band::Safe);
}

#[test]
fn a_tools_own_packages_are_left_alone() {
    let h = Home::new();
    h.file(".editor/extensions/lint/package.json", 10);
    h.file(".editor/extensions/lint/node_modules/a.js", 2 << 20);
    h.age(".editor", 400);
    assert!(h.analyze().is_empty());
}

#[test]
fn worktrees_need_everything_saved() {
    let h = Home::new();
    h.file("Code/keep", 1);
    h.git("Code", "git init -q --bare remote; git clone -q remote main; cd main; git config user.email t@t; git config user.name t
        echo .env > .gitignore; git add .; git commit -qm a; git push -q origin HEAD
        for n in clean dirty secret; do git worktree add -q ../wt/$n -b $n; done");
    for n in ["clean", "dirty", "secret"] {
        h.file(&format!("Code/wt/{n}/node_modules/a.js"), 2 << 20);
        fs::write(
            h.root.join(format!("Code/wt/{n}/.gitignore")),
            ".env\nnode_modules\n",
        )
        .unwrap();
        h.git(
            &format!("Code/wt/{n}"),
            "git add .gitignore; git commit -qm b; git push -q origin HEAD",
        );
    }
    h.file("Code/wt/dirty/notes.md", 10);
    h.file("Code/wt/secret/.env", 10);
    h.age("Code", 60);
    let all = h.analyze();
    let clean = get(&all, "wt/clean");
    assert_eq!(
        (clean.group, clean.band, clean.suggested),
        ("worktrees", Band::Review, true)
    );
    assert!(
        !all.iter()
            .any(|c| c.path.ends_with("wt/dirty") || c.path.ends_with("Code/main"))
    );
    assert!(get(&all, "wt/secret").score < clean.score);
}

#[test]
fn removed_apps_need_review_and_installed_ones_are_left_out() {
    let mut h = Home::new();
    h.apps.add("Slack.app", "com.tinyspeck.slackmacgap");
    h.file("Library/Application Support/Linear/db", 25 << 20);
    h.file("Library/Application Support/Slack/db", 25 << 20);
    h.file("Library/Application Support/Slack/Code Cache/js", 2 << 20);
    h.file(
        "Library/Caches/com.tinyspeck.slackmacgap.ShipIt/update.zip",
        2 << 20,
    );
    h.file("Library/Caches/com.apple.thing/x", 2 << 20);
    h.age("Library", 120);
    let all = h.analyze();
    assert_eq!(
        (
            get(&all, "Support/Linear").band,
            get(&all, "Support/Linear").group
        ),
        (Band::Review, "leftovers")
    );
    assert_eq!(get(&all, "Slack/Code Cache").band, Band::Safe);
    assert_eq!(get(&all, "ShipIt").group, "updates");
    assert!(
        !all.iter()
            .any(|c| c.path.ends_with("Support/Slack") || c.path.contains("com.apple"))
    );
}

#[test]
fn old_installers_need_review_and_media_is_never_suggested() {
    let h = Home::new();
    h.file("Downloads/App.dmg", 2 << 20);
    h.file("Downloads/New.dmg", 2 << 20);
    h.file("Movies/film.mp4", 2 << 20);
    h.age("Downloads/App.dmg", 200);
    h.age("Downloads/New.dmg", 3);
    h.age("Movies", 900);
    let all = h.analyze();
    assert_eq!(
        (get(&all, "App.dmg").band, get(&all, "App.dmg").suggested),
        (Band::Review, true)
    );
    assert!(!get(&all, "New.dmg").suggested);
    assert_eq!(all.len(), 2);
}
