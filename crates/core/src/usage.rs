//! Which files running programs and tool configs rely on.

use std::collections::BTreeMap;
use std::process::Command;

use serde_json::Value;

/// These touch files all over the disk without depending on them.
const IGNORED: &[&str] = &[
    "NotificationCenter",
    "Finder",
    "mds",
    "mds_stores",
    "mdworker",
    "QuickLookUIService",
    "quicklookd",
    "Spotlight",
    "fseventsd",
    "lsof",
    "DaisyDisk",
    "auceps-disk",
    "AucepsDisk",
    "backupd",
    "mdworker_shared",
    "mdbulkimport",
    "QuickLookSatellite",
    "bird",
    "fileproviderd",
];

#[derive(Default)]
pub struct Usage {
    /// Lowercase path -> who uses it.
    paths: BTreeMap<String, String>,
}

impl Usage {
    pub fn add(&mut self, path: &str, who: &str) {
        let path = path.trim_end_matches('/').to_lowercase();
        if path.matches('/').count() >= 2 {
            self.paths.entry(path).or_insert_with(|| who.to_string());
        }
    }

    /// Names one user of the item or of anything inside it.
    pub fn user_of(&self, path: &str) -> Option<&str> {
        let path = path.trim_end_matches('/').to_lowercase();
        if let Some(who) = self.paths.get(&path) {
            return Some(who);
        }
        let inside = format!("{path}/");
        self.paths
            .range(inside.clone()..)
            .next()
            .filter(|(p, _)| p.starts_with(&inside))
            .map(|(_, who)| who.as_str())
    }

    pub fn collect(home: &str) -> Usage {
        let mut usage = Usage::default();
        usage.add_processes(home);
        usage.add_configs(home);
        usage
    }

    fn add_processes(&mut self, home: &str) {
        let uid = unsafe { libc::getuid() }.to_string();
        let lsof = run("/usr/sbin/lsof", &["-nP", "-w", "-u", &uid, "-Fcn"]);
        let mut command = String::new();
        for line in lsof.lines() {
            match line.split_at_checked(1) {
                // lsof writes a space in a command name as `\x20`.
                Some(("c", name)) => command = name.replace("\\x20", " "),
                Some(("n", path)) if path.starts_with('/') && !is_ignored(&command) => {
                    self.add(path, &command)
                }
                _ => {}
            }
        }
        for line in run("/bin/ps", &["-axo", "ucomm=,args="]).lines() {
            let Some((name, args)) = line.trim().split_once(' ') else {
                continue;
            };
            if !is_ignored(name) {
                self.add_text(args, name, home);
            }
        }
    }

    fn add_configs(&mut self, home: &str) {
        let read = |rel: &str| std::fs::read_to_string(format!("{home}/{rel}")).unwrap_or_default();
        for (rel, who) in [
            (".claude.json", "Claude Code"),
            (
                "Library/Application Support/Claude/claude_desktop_config.json",
                "Claude",
            ),
            (".cursor/mcp.json", "Cursor"),
        ] {
            if let Ok(json) = serde_json::from_str::<Value>(&read(rel)) {
                self.add_mcp_servers(&json, who, home);
            }
        }
        // Codex lists every trusted project too, so only the server sections count.
        let mut in_server = false;
        for line in read(".codex/config.toml").lines() {
            if line.starts_with('[') {
                in_server = line.starts_with("[mcp_servers");
            } else if in_server {
                self.add_text(line, "Codex", home);
            }
        }
        for rel in [
            ".zshrc",
            ".zshenv",
            ".zprofile",
            ".bashrc",
            ".bash_profile",
            ".config/fish/config.fish",
        ] {
            self.add_text(&read(rel), "your shell", home);
        }
        self.add_text(&run("/usr/bin/crontab", &["-l"]), "a scheduled job", home);
        for dir in [
            format!("{home}/Library/LaunchAgents"),
            "/Library/LaunchAgents".into(),
            "/Library/LaunchDaemons".into(),
        ] {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if let Ok(value) = plist::Value::from_file(entry.path()) {
                    let mut text = Vec::new();
                    plist_strings(&value, &mut text);
                    for s in text {
                        self.add_value(&s, "a background service", home);
                    }
                }
            }
        }
    }

    /// Reads only the commands of configured tools. These files can also hold API keys.
    fn add_mcp_servers(&mut self, json: &Value, who: &str, home: &str) {
        let projects = json["projects"]
            .as_object()
            .into_iter()
            .flat_map(|p| p.values());
        for holder in std::iter::once(json).chain(projects) {
            for server in holder["mcpServers"]
                .as_object()
                .into_iter()
                .flat_map(|s| s.values())
            {
                let args = server["args"].as_array().into_iter().flatten();
                for value in std::iter::once(&server["command"]).chain(args) {
                    if let Some(s) = value.as_str() {
                        self.add_value(s, who, home);
                    }
                }
            }
        }
    }

    /// A single setting, where a path may contain spaces.
    fn add_value(&mut self, text: &str, who: &str, home: &str) {
        match expand(text, home) {
            Some(path) => self.add(&path, who),
            None => self.add_text(text, who, home),
        }
    }

    fn add_text(&mut self, text: &str, who: &str, home: &str) {
        for word in text.split(|c: char| c.is_whitespace() || "\"'`=:;,()[]{}<>|&".contains(c)) {
            if let Some(path) = expand(word, home) {
                self.add(&path, who);
            }
        }
    }
}

fn expand(word: &str, home: &str) -> Option<String> {
    for prefix in ["~/", "$HOME/", "${HOME}/"] {
        if let Some(rest) = word.strip_prefix(prefix) {
            return Some(format!("{home}/{rest}"));
        }
    }
    word.starts_with('/').then(|| word.to_string())
}

fn is_ignored(command: &str) -> bool {
    IGNORED
        .iter()
        .any(|i| command == *i || (command.len() >= 9 && i.starts_with(command)))
}

fn plist_strings(value: &plist::Value, out: &mut Vec<String>) {
    match value {
        plist::Value::String(s) => out.push(s.clone()),
        plist::Value::Array(a) => a.iter().for_each(|v| plist_strings(v, out)),
        plist::Value::Dictionary(d) => d.values().for_each(|v| plist_strings(v, out)),
        _ => {}
    }
}

pub fn run(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_users_inside_a_folder_and_ignores_similar_names() {
        let mut u = Usage::default();
        u.add("/Users/me/code/render/src/mcp.ts", "Claude Code");
        assert_eq!(u.user_of("/Users/me/Code/render"), Some("Claude Code"));
        assert_eq!(u.user_of("/Users/me/Code/rend"), None);
        assert_eq!(u.user_of("/Users/me/Code/render-old"), None);
        assert_eq!(u.user_of("/Users/me/Code/render/src/mcp.ts/x"), None);
    }

    #[test]
    fn reads_tool_commands_but_not_secrets() {
        let json = serde_json::json!({
            "projects": {"/Users/me/trusted": {"mcpServers": {"a": {"command": "node", "args": ["/Users/me/My Tools/server.js"]}}}},
            "mcpServers": {"b": {"command": "npx", "args": ["--api-key", "secret"], "env": {"DIR": "/Users/me/env-only"}}}
        });
        let mut u = Usage::default();
        u.add_mcp_servers(&json, "Claude Code", "/Users/me");
        assert_eq!(u.user_of("/Users/me/My Tools"), Some("Claude Code"));
        assert_eq!(u.user_of("/Users/me/trusted"), None);
        assert!(u.paths.keys().all(|k| !k.contains("secret")));
    }

    #[test]
    fn expands_home_in_shell_files() {
        let mut u = Usage::default();
        u.add_text(
            "export PATH=\"$HOME/tools/bin:$PATH\"\nsource ~/kit/init.sh",
            "your shell",
            "/Users/me",
        );
        assert!(u.user_of("/Users/me/tools").is_some() && u.user_of("/Users/me/kit").is_some());
    }
}
