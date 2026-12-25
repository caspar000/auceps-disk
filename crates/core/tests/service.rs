use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use auceps_core::service::{Confirmed, Service};
use serde_json::{Value, json};

struct Rig {
    _dir: tempfile::TempDir,
    home: PathBuf,
    app: Arc<Service>,
}

impl Rig {
    fn new(files: &[(&str, usize)]) -> Rig {
        // The usual temporary folder is inside /private/var, which is locked.
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let home = dir.path().canonicalize().unwrap().join("me");
        fs::create_dir(&home).unwrap();
        let app = Service::new(home.to_str().unwrap(), &dir.path().join("data"), || {}).unwrap();
        let rig = Rig {
            _dir: dir,
            home,
            app,
        };
        files.iter().for_each(|(p, mb)| rig.file(p, *mb));
        rig
    }
    fn file(&self, rel: &str, mb: usize) {
        let p = self.home.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![1u8; (mb << 20).max(10)]).unwrap();
    }
    fn path(&self, rel: &str) -> String {
        self.home.join(rel).to_str().unwrap().into()
    }
    fn sh(&self, script: &str) {
        let ok = Command::new("/bin/sh")
            .arg("-ec")
            .arg(script)
            .current_dir(&self.home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "{script}");
    }
    fn wait(&self, done: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..1000 {
            let s = self.app.status();
            if done(&s) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out: {}", self.app.status());
    }
    fn scan(&self) {
        self.app.start_scan(self.home.to_str().unwrap()).unwrap();
        self.wait(|s| {
            s["scan"]["analyzed"] == true && s["analyzing"] == false && s["progress"].is_null()
        });
    }
    fn stage(&self, rel: &str) -> Value {
        self.app.stage(&[self.path(rel)]).unwrap()
    }
    fn staged(&self) -> Vec<String> {
        self.app.staged()["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["path"].as_str().unwrap().into())
            .collect()
    }
    fn delete(&self, items: &[(&str, &[&str])]) -> Value {
        let items = items
            .iter()
            .map(|(p, a)| Confirmed {
                path: self.path(p),
                accepted: a.iter().map(|s| s.to_string()).collect(),
            })
            .collect();
        self.app.delete("permanent", items, None).unwrap();
        self.wait(|s| s["job"]["running"] == false)["job"].clone()
    }
}

#[test]
fn deletes_confirmed_items_and_records_them() {
    let r = Rig::new(&[("old/a.bin", 3), ("keep/b.bin", 2)]);
    r.scan();
    r.stage("old");
    let job = r.delete(&[("old", &[])]);
    assert_eq!(job["results"][0]["ok"], true, "{job}");
    assert!(!r.home.join("old").exists() && r.home.join("keep/b.bin").exists());
    assert!(r.staged().is_empty());
    assert_eq!(r.app.chart(&r.path(""), 3).unwrap()["size"], 2 << 20);
    let history = r.app.history().unwrap();
    assert_eq!(
        (&history[0]["path"], &history[0]["addedBy"]),
        (&json!(r.path("old")), &json!("you"))
    );
}

#[test]
fn an_item_added_after_the_user_confirmed_is_not_deleted() {
    let r = Rig::new(&[("one/a.bin", 1), ("two/b.bin", 1)]);
    r.scan();
    r.stage("one");
    // The agent adds a second item while the confirmation window is open.
    r.app
        .stage_for_agent("agent", &r.path("two"), "unused", "high")
        .unwrap();
    r.delete(&[("one", &[])]);
    assert!(r.home.join("two/b.bin").exists());
    assert_eq!(r.staged(), [r.path("two")]);
}

#[test]
fn an_item_that_was_swapped_is_skipped() {
    let r = Rig::new(&[("a/x.bin", 1), ("b/x.bin", 1), ("precious/x.bin", 1)]);
    r.scan();
    r.stage("a");
    r.stage("b");
    fs::rename(r.home.join("a"), r.home.join("gone")).unwrap();
    symlink(r.home.join("precious"), r.home.join("a")).unwrap();
    fs::rename(r.home.join("b"), r.home.join("gone2")).unwrap();
    r.file("b/new.bin", 1);
    let job = r.delete(&[("a", &[]), ("b", &[])]);
    assert!(
        job["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["ok"] == false),
        "{job}"
    );
    assert!(r.home.join("precious/x.bin").exists() && r.home.join("b/new.bin").exists());
}

#[test]
fn a_parent_folder_swapped_for_a_link_is_noticed() {
    let r = Rig::new(&[("p/item/x.bin", 1), ("other/item/x.bin", 1)]);
    r.scan();
    r.stage("p/item");
    fs::rename(r.home.join("p"), r.home.join("p-old")).unwrap();
    symlink(r.home.join("other"), r.home.join("p")).unwrap();
    let job = r.delete(&[("p/item", &[])]);
    assert_eq!(job["results"][0]["ok"], false);
    assert!(r.home.join("other/item/x.bin").exists() && r.home.join("p-old/item/x.bin").exists());
}

#[test]
fn unsaved_work_needs_the_users_agreement_and_stops_an_agent() {
    let r = Rig::new(&[("Code/app/big.bin", 2)]);
    r.sh("cd Code/app; git init -q");
    r.scan();
    let path = r.path("Code/app");
    let refused = r
        .app
        .stage_for_agent("agent", &path, "old", "high")
        .unwrap_err();
    assert!(refused.contains("Unsaved work"), "{refused}");
    // Neither a parent folder nor something inside gets around it.
    assert!(
        r.app
            .stage_for_agent("agent", &r.path("Code"), "old", "high")
            .is_err()
    );
    assert!(
        r.app
            .stage_for_agent("agent", &r.path("Code/app/big.bin"), "old", "high")
            .is_err()
    );
    r.stage("Code/app");
    assert_eq!(r.app.review().unwrap()[0]["warnings"][0]["code"], "unsaved");
    assert_eq!(r.delete(&[("Code/app", &[])])["results"][0]["ok"], false);
    assert!(r.home.join("Code/app/big.bin").exists());
    assert_eq!(
        r.delete(&[("Code/app", &["unsaved"])])["results"][0]["ok"],
        true
    );
}

#[test]
fn an_agent_cannot_add_protected_kept_or_locked_items() {
    let r = Rig::new(&[
        (".ssh/id", 0),
        ("Library/Messages/chat.db", 2),
        ("Movies/a.mp4", 2),
        ("stuff/keep/x.bin", 2),
        ("stuff/y.bin", 2),
    ]);
    r.scan();
    r.app.keep(&r.path("stuff/keep"), "tax records").unwrap();
    for p in [
        ".ssh",
        ".ssh/id",
        "Library/Messages",
        "Library/Messages/chat.db",
        "Library",
        "Movies",
        "stuff/keep",
        "stuff/keep/x.bin",
        "stuff",
        "",
    ] {
        assert!(
            r.app
                .stage_for_agent("agent", &r.path(p), "x", "high")
                .is_err(),
            "{p}"
        );
    }
    assert!(
        r.app
            .stage_for_agent(
                "agent",
                &format!("{}/../me/stuff/keep", r.home.display()),
                "x",
                "high"
            )
            .is_err()
    );
    let kept = r
        .app
        .stage_for_agent("agent", &r.path("stuff/keep"), "x", "high")
        .unwrap_err();
    assert!(kept.contains("tax records"));
    r.app
        .stage_for_agent("agent", &r.path("stuff/y.bin"), "x", "high")
        .unwrap();
    assert_eq!(r.staged(), [r.path("stuff/y.bin")]);
}

#[test]
fn an_agent_removes_only_what_an_agent_added() {
    let r = Rig::new(&[("a/x.bin", 1), ("b/x.bin", 1)]);
    r.scan();
    r.stage("a");
    r.app
        .stage_for_agent("agent", &r.path("b"), "x", "high")
        .unwrap();
    assert!(r.app.unstage_for_agent(&r.path("a")).is_err());
    r.app.unstage_for_agent(&r.path("b")).unwrap();
    assert_eq!(r.staged(), [r.path("a")]);
}

#[test]
fn a_folder_replaces_items_inside_it() {
    let r = Rig::new(&[("a/b/x.bin", 1), ("a/y.bin", 1)]);
    r.scan();
    r.stage("a/b");
    r.stage("a");
    r.stage("a/y.bin");
    assert_eq!(r.staged(), [r.path("a")]);
    assert_eq!(r.app.staged()["listed"], 2 << 20);
}

#[test]
fn offers_the_package_store_when_it_would_free_shared_space() {
    let r = Rig::new(&[
        (".bun/install/cache/lib/a.bin", 120),
        ("Code/old/package.json", 0),
        ("Code/old/bun.lock", 0),
    ]);
    r.sh("mkdir -p Code/old/node_modules; cp -c .bun/install/cache/lib/a.bin Code/old/node_modules/a.bin
        find Code -type f -exec touch -t 202001010000 {} +");
    r.scan();
    r.stage("Code/old/node_modules");
    let s = r.app.staged();
    assert_eq!(
        (s["listed"].as_u64(), s["frees"].as_u64()),
        (Some(120 << 20), Some(0))
    );
    assert_eq!(s["offer"]["paths"], json!([r.path(".bun/install/cache")]));
    assert!(s["offer"]["frees"].as_u64().unwrap() >= 120 << 20);
}

#[test]
fn the_last_scan_and_settings_survive_a_restart() {
    let r = Rig::new(&[("a/x.bin", 1), ("b/x.bin", 1)]);
    r.scan();
    r.stage("a");
    r.app.keep(&r.path("b"), "mine").unwrap();
    let again = Service::new(r.home.to_str().unwrap(), r.app.data_dir(), || {}).unwrap();
    again.load_last_scan();
    for _ in 0..500 {
        if again.status()["scan"]["analyzed"] == true {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(again.staged()["listed"], 1 << 20);
    assert_eq!(again.keeps()[0].reason, "mine");
}
