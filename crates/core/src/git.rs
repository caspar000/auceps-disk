//! Checks whether a repository holds work that exists nowhere else.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default)]
pub struct RepoState {
    pub worktree: bool,
    pub changed: usize,
    pub unpushed: usize,
    pub stashed: usize,
    pub last_commit: u32,
    /// Files git ignores that no tool can recreate, such as `.env`.
    pub ignored_files: Vec<String>,
}

impl RepoState {
    pub fn unsaved(&self) -> Option<String> {
        let part = |n: usize, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {many}")),
        };
        let parts: Vec<String> = [
            part(self.changed, "uncommitted file", "uncommitted files"),
            part(self.unpushed, "unpushed commit", "unpushed commits"),
            part(self.stashed, "stash", "stashes"),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// Folder names that builds and installs create, so git ignoring them is no concern.
const RECREATED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".turbo",
    ".nuxt",
    ".output",
    ".svelte-kit",
    ".parcel-cache",
    ".angular",
    ".expo",
    ".venv",
    "venv",
    ".gradle",
    ".godot",
    "Pods",
    "__pycache__",
    ".vite",
    ".astro",
    ".DS_Store",
    "coverage",
    ".cache",
    "vendor",
    "test-results",
    "playwright-report",
    "next-env.d.ts",
    ".eslintcache",
    ".pnpm-store",
];

fn git(dir: &str, args: &[&str]) -> Command {
    static GIT: OnceLock<&str> = OnceLock::new();
    let program = GIT.get_or_init(|| {
        ["/opt/homebrew/bin/git", "/usr/local/bin/git"]
            .into_iter()
            .find(|p| Path::new(p).exists())
            .unwrap_or("/usr/bin/git")
    });
    let mut c = Command::new(program);
    // A repository's own config could otherwise start programs during `status`.
    c.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-C",
        dir,
    ])
    .args(args)
    .env("GIT_OPTIONAL_LOCKS", "0")
    .env("GIT_TERMINAL_PROMPT", "0")
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    c
}

fn output(dir: &str, args: &[&str]) -> Option<String> {
    let out = git(dir, args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// `None` means git could not read the repository, which callers treat as unsafe.
pub fn inspect(dir: &str) -> Option<RepoState> {
    let status = output(dir, &["status", "--porcelain", "--ignored"])?;
    let worktree = is_worktree(dir);
    let branch = output(dir, &["branch", "--show-current"]).unwrap_or_default();
    let (ignored, changed): (Vec<&str>, Vec<&str>) =
        status.lines().partition(|l| l.starts_with("!!"));
    let has_commits = output(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_some();
    let unpushed = if has_commits {
        let scope = if worktree { "HEAD" } else { "--branches" };
        output(
            dir,
            &["rev-list", "--count", "HEAD", scope, "--not", "--remotes"],
        )?
        .parse()
        .ok()?
    } else {
        0
    };
    let stashes = output(dir, &["stash", "list"]).unwrap_or_default();
    // Worktrees share their stashes, so only those made on this branch count.
    let stashed = stashes
        .lines()
        .filter(|l| !worktree || (!branch.is_empty() && l.contains(&format!("n {branch}:"))))
        .count();
    Some(RepoState {
        worktree,
        changed: changed.len(),
        unpushed,
        stashed,
        last_commit: output(dir, &["log", "-1", "--format=%ct"])
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        ignored_files: ignored
            .iter()
            .map(|l| l[3..].trim_matches('"').trim_end_matches('/').to_string())
            .filter(|p| {
                !p.split('/').any(|c| {
                    RECREATED.contains(&c) || c.ends_with(".tsbuildinfo") || c.ends_with(".log")
                })
            })
            .collect(),
    })
}

/// A worktree's `.git` is a file pointing into the main repository.
pub fn is_worktree(dir: &str) -> bool {
    std::fs::read_to_string(format!("{dir}/.git")).is_ok_and(|s| s.contains("/worktrees/"))
}

/// Which of `paths` git ignores.
pub fn ignored(repo: &str, paths: &[String]) -> Vec<String> {
    let mut command = git(repo, &["check-ignore", "-z", "--stdin"]);
    let Ok(mut child) = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() else {
        return Vec::new();
    };
    let input = paths.join("\0");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child.wait_with_output();
    let _ = writer.join();
    out.map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// Uncommitted changes below one path of a repository.
pub fn changed_below(repo: &str, path: &str) -> Option<usize> {
    output(repo, &["status", "--porcelain", "--", path]).map(|s| s.lines().count())
}

pub fn last_commit(repo: &str) -> u32 {
    output(repo, &["log", "-1", "--format=%ct"])
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, script: &str) {
        let ok = Command::new("/bin/sh")
            .arg("-ec")
            .arg(script)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "{script}");
    }
    const ID: &str = "git config user.email t@t; git config user.name t;";

    #[test]
    fn spots_unsaved_work() {
        let t = tempfile::tempdir().unwrap();
        sh(t.path(), &format!("git init -q --bare remote; git clone -q remote work; cd work; {ID}
            printf '.env\\nnode_modules\\n' > .gitignore; git add .; git commit -qm a; git push -q origin HEAD"));
        let work = t.path().join("work");
        let dir = work.to_str().unwrap();
        assert_eq!(inspect(dir).unwrap().unsaved(), None);
        sh(
            &work,
            "echo x > new.txt; mkdir node_modules; touch node_modules/a; echo s > .env",
        );
        let s = inspect(dir).unwrap();
        assert_eq!(s.unsaved().unwrap(), "1 uncommitted file");
        assert_eq!(s.ignored_files, [".env"]);
        sh(&work, "git add .; git commit -qm b");
        assert_eq!(
            inspect(dir).unwrap().unsaved().unwrap(),
            "1 unpushed commit"
        );
        sh(
            &work,
            "git push -q origin HEAD; git worktree add -q ../tree -b side",
        );
        let tree = t.path().join("tree");
        let s = inspect(tree.to_str().unwrap()).unwrap();
        assert!(s.worktree && s.unsaved().is_none());
        sh(&tree, "echo y > new.txt; git stash -q");
        assert_eq!(
            inspect(tree.to_str().unwrap()).unwrap().unsaved().unwrap(),
            "1 stash"
        );
    }

    #[test]
    fn reports_ignored_paths() {
        let t = tempfile::tempdir().unwrap();
        sh(
            t.path(),
            "git init -q; echo dist > .gitignore; mkdir dist src; touch dist/a src/b",
        );
        let dir = t.path().canonicalize().unwrap();
        let p = |s: &str| dir.join(s).to_str().unwrap().to_string();
        assert_eq!(
            ignored(dir.to_str().unwrap(), &[p("dist"), p("src")]),
            [p("dist")]
        );
    }
}
