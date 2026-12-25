//! Installed apps, used to recognize data that a removed app left behind.

use std::collections::HashSet;

use crate::tree::Tree;

#[derive(Default)]
pub struct Apps {
    ids: HashSet<String>,
    names: HashSet<String>,
    /// Command-line tools, matched by exact name because theirs are short.
    tools: HashSet<String>,
    pub has_xcode: bool,
}

pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Apps {
    pub fn add(&mut self, name: &str, id: &str) {
        let name = normalize(name.trim_end_matches(".app"));
        self.has_xcode |= name == "xcode";
        if name.len() >= 2 {
            self.names.insert(name);
        }
        if !id.is_empty() {
            self.ids.insert(id.to_lowercase());
        }
    }

    pub fn collect(tree: &Tree) -> Apps {
        let mut apps = Apps::default();
        let mut found = Vec::new();
        tree.walk(0, |i| {
            let name = tree.name(i);
            let is_app = name.ends_with(".app") && tree.node(i).is_dir();
            if is_app {
                found.push(tree.path(i));
            }
            !is_app && !matches!(name, "node_modules" | ".Trash" | "Caches")
        });
        for dir in [
            "/System/Applications",
            "/System/Applications/Utilities",
            "/System/Library/CoreServices",
            "/Applications",
            "/Applications/Utilities",
        ] {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = e.path().to_string_lossy().into_owned();
                if path.ends_with(".app") {
                    found.push(path);
                }
            }
        }
        for path in found {
            let info = plist::Value::from_file(format!("{path}/Contents/Info.plist")).ok();
            let get = |key: &str| {
                info.as_ref()
                    .and_then(|v| v.as_dictionary()?.get(key)?.as_string().map(str::to_string))
                    .unwrap_or_default()
            };
            apps.add(
                path.rsplit('/').next().unwrap_or(""),
                &get("CFBundleIdentifier"),
            );
            apps.add(&get("CFBundleName"), "");
            apps.add(&get("CFBundleExecutable"), "");
        }
        // Command-line tools keep data in the same places as apps.
        let home = std::env::var("HOME").unwrap_or_default();
        for dir in [
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
            format!("{home}/.local/bin"),
            format!("{home}/.bun/bin"),
            format!("{home}/.cargo/bin"),
        ] {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                apps.tools
                    .insert(normalize(&e.file_name().to_string_lossy()));
            }
        }
        apps
    }

    /// Errs towards "installed": a vendor's other app or a similar name is enough.
    pub fn owns(&self, folder: &str) -> bool {
        let lower = folder.to_lowercase();
        let parts: Vec<&str> = lower.split('.').collect();
        if parts.len() >= 3 {
            let vendor = format!("{}.{}.", parts[0], parts[1]);
            if self.ids.iter().any(|id| id.starts_with(&vendor)) {
                return true;
            }
            // A team prefix or `group.` can come before the real identifier.
            if self.ids.iter().any(|id| lower.contains(id.as_str())) {
                return true;
            }
        }
        let name = normalize(folder);
        let similar = |other: &String| {
            other == &name
                || (other.len() >= 4 && name.contains(other.as_str()))
                || (name.len() >= 4 && other.contains(&name))
        };
        self.tools.contains(&name)
            || self.names.iter().any(similar)
            || self
                .ids
                .iter()
                .any(|id| name.len() >= 4 && normalize(id).contains(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_data_folders_to_apps() {
        let mut a = Apps::default();
        a.add("Visual Studio Code.app", "com.microsoft.VSCode");
        a.add("Slack.app", "com.tinyspeck.slackmacgap");
        for owned in [
            "Slack",
            "com.tinyspeck.slackmacgap.ShipIt",
            "com.microsoft.VSCode.helper",
            "group.com.tinyspeck.slackmacgap",
        ] {
            assert!(a.owns(owned), "{owned}");
        }
        for left in ["Linear", "com.linear.app", "Hytale"] {
            assert!(!a.owns(left), "{left}");
        }
    }
}
