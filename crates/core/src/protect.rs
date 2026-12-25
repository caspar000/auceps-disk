//! Locations that must not be deleted, or that only the user may touch.

use crate::tree::{DATA_VOLUME, Tree};

#[derive(Debug, Clone, PartialEq)]
pub enum Guard {
    Open,
    /// The user can delete it after a warning. An agent can't add it.
    Protected(String),
    /// Nobody can delete it from this app.
    Locked(String),
}

pub fn is_within(path: &str, parent: &str) -> bool {
    parent == "/"
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Folders macOS or the shell expect to exist. Their contents may be removable.
const FIXED: &[&str] = &[
    "/applications/utilities",
    "/library/application support",
    "/library/audio",
    "/library/caches",
    "/library/developer",
    "/library/frameworks",
    "/library/launchagents",
    "/library/launchdaemons",
    "/library/logs",
    "/library/preferences",
    "/opt/homebrew/bin",
    "/opt/homebrew/cellar",
    "/opt/homebrew/caskroom",
    "/opt/homebrew/etc",
    "/opt/homebrew/lib",
    "/opt/homebrew/library",
    "/opt/homebrew/opt",
    "/opt/homebrew/share",
    "/opt/homebrew/var",
    "/private/tmp",
    "/users/shared",
    "/usr/local",
    "/volumes",
];
const FIXED_IN_HOME: &[&str] = &[
    ".cache",
    ".config",
    ".local/share",
    ".trash",
    "applications",
    "desktop",
    "documents",
    "downloads",
    "library/application support",
    "library/caches",
    "library/containers",
    "library/developer",
    "library/group containers",
    "library/logs",
    "library/preferences",
    "movies",
    "music",
    "pictures",
    "public",
];
const SYSTEM: &[&str] = &[
    "/bin",
    "/cores",
    "/dev",
    "/library/apple",
    "/library/keychains",
    "/library/systemextensions",
    "/private/etc",
    "/private/var",
    "/sbin",
    "/system",
];
const PRIVATE_IN_HOME: &[(&str, &str)] = &[
    (".aws", "Cloud logins"),
    (".claude", "Claude settings and chat history"),
    (".codex", "Codex settings and chat history"),
    (".config/gh", "GitHub login"),
    (".gnupg", "Encryption keys"),
    (".kube", "Cluster logins"),
    (".ssh", "SSH keys"),
    ("library/accounts", "Account settings"),
    ("library/application support/1password", "Passwords"),
    ("library/application support/addressbook", "Contacts"),
    ("library/application support/arc", "Browser profile"),
    ("library/application support/bitwarden", "Passwords"),
    (
        "library/application support/bravesoftware",
        "Browser profile",
    ),
    ("library/application support/chromium", "Browser profile"),
    ("library/application support/firefox", "Browser profile"),
    (
        "library/application support/google/chrome",
        "Browser profile",
    ),
    (
        "library/application support/microsoft edge",
        "Browser profile",
    ),
    ("library/application support/mobilesync", "iPhone backups"),
    ("library/application support/signal", "Message history"),
    (
        "library/application support/telegram desktop",
        "Message history",
    ),
    ("library/application support/vivaldi", "Browser profile"),
    ("library/application support/zen", "Browser profile"),
    ("library/calendars", "Calendars"),
    ("library/cloudstorage", "Cloud files"),
    ("library/containers/com.apple.safari", "Browser profile"),
    ("library/containers/com.bitwarden.desktop", "Passwords"),
    ("library/cookies", "Website logins"),
    ("library/group containers/group.com.apple.notes", "Notes"),
    (
        "library/group containers/group.net.whatsapp.whatsapp.shared",
        "Message history",
    ),
    ("library/keychains", "Passwords and keys"),
    ("library/mail", "Mail"),
    ("library/messages", "Message history"),
    ("library/mobile documents", "iCloud Drive files"),
    ("library/safari", "Browser profile"),
];
const PRIVATE_SUFFIXES: &[(&str, &str)] = &[
    (".photoslibrary", "Photo library"),
    (".musiclibrary", "Music library"),
    (".tvlibrary", "TV library"),
    (".keychain-db", "Passwords and keys"),
];
/// Worth a warning when they are anywhere inside a folder.
const KEY_FOLDERS: &[(&str, &str)] = &[(".gnupg", "Encryption keys"), (".ssh", "SSH keys")];

pub struct Protection {
    home: String,
    own_data: String,
}

impl Protection {
    pub fn new(home: &str, data_dir: &str) -> Self {
        Protection {
            home: home.to_lowercase(),
            own_data: data_dir.to_lowercase(),
        }
    }

    fn in_home<'a>(&self, path: &'a str) -> Option<&'a str> {
        path.strip_prefix(self.home.as_str())?.strip_prefix('/')
    }

    /// Checks the path alone, without looking at what a folder contains.
    pub fn check_path(&self, path: &str) -> Guard {
        // The startup disk ignores case, so `~/LIBRARY` is `~/Library`.
        let full = path.to_lowercase();
        let data = DATA_VOLUME.to_lowercase();
        let p = full
            .strip_prefix(&data)
            .filter(|p| !p.is_empty())
            .unwrap_or(&full);
        let locked = |why: &str| Guard::Locked(why.to_string());
        if !p.starts_with('/') || p.split('/').any(|c| c == ".." || c == ".") {
            return locked("Not a plain absolute path");
        }
        if is_within(&self.home, p) || (p.starts_with("/volumes/") && p.matches('/').count() == 2) {
            return locked("Holds a whole drive or home folder");
        }
        if is_within(p, &self.own_data) || is_within(&self.own_data, p) {
            return locked("AucepsDisk's own data");
        }
        if p != full
            && ![
                "/users",
                "/applications",
                "/library",
                "/opt",
                "/private",
                "/usr/local",
            ]
            .iter()
            .any(|t| is_within(p, t))
        {
            return locked("Part of macOS");
        }
        if SYSTEM.iter().any(|s| is_within(p, s) || is_within(s, p))
            || (is_within(p, "/usr") && !is_within(p, "/usr/local"))
        {
            return locked("Part of macOS");
        }
        if FIXED.iter().any(|f| is_within(f, p))
            || ["/applications", "/library", "/opt"].contains(&p)
        {
            return locked("A folder macOS needs. Pick items inside it instead");
        }
        if let Some(rel) = self.in_home(p) {
            if rel == "library" || FIXED_IN_HOME.iter().any(|f| is_within(f, rel)) {
                return locked("A standard folder. Pick items inside it instead");
            }
            if let Some((_, why)) = PRIVATE_IN_HOME
                .iter()
                .find(|(f, _)| is_within(rel, f) || is_within(f, rel))
            {
                return Guard::Protected(why.to_string());
            }
        } else if p.starts_with("/users/") && !is_within(p, "/users/shared") {
            return Guard::Protected("Another user's files".into());
        }
        for part in p.split('/') {
            if let Some((_, why)) = PRIVATE_SUFFIXES.iter().find(|(s, _)| part.ends_with(s)) {
                return Guard::Protected(why.to_string());
            }
        }
        // Copies elsewhere, such as an old home folder on a backup drive. Projects have
        // their own .claude and .codex folders, so those count only in the home folder.
        let slashed = format!("{p}/");
        if let Some((_, why)) = PRIVATE_IN_HOME
            .iter()
            .filter(|(f, _)| !matches!(*f, ".claude" | ".codex"))
            .find(|(f, _)| slashed.contains(&format!("/{f}/")))
        {
            return Guard::Protected(format!("{why}, in a copy outside your home folder"));
        }
        Guard::Open
    }

    /// Also looks inside the folder for protected libraries.
    pub fn check(&self, path: &str, tree: Option<(&Tree, u32)>) -> Guard {
        let guard = self.check_path(path);
        let (Guard::Open, Some((tree, node))) = (&guard, tree) else {
            return guard;
        };
        let mut found = None;
        tree.walk(node, |i| {
            if found.is_none() {
                let name = tree.name(i).to_lowercase();
                found = PRIVATE_SUFFIXES
                    .iter()
                    .find(|(s, _)| name.len() > s.len() && name.ends_with(s))
                    .or_else(|| {
                        KEY_FOLDERS
                            .iter()
                            .find(|(k, _)| name == *k && tree.node(i).is_dir())
                    });
            }
            found.is_none()
        });
        match found {
            Some((_, why)) => Guard::Protected(format!("Contains a protected item: {why}")),
            None => guard,
        }
    }

    /// Music, films, pictures and games: shown in the chart, never suggested.
    pub fn is_personal(&self, path: &str) -> bool {
        let p = path.to_lowercase();
        self.in_home(&p).is_some_and(|rel| {
            [
                "movies",
                "music",
                "pictures",
                "library/application support/steam/steamapps",
            ]
            .iter()
            .any(|f| is_within(rel, f))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(path: &str) -> Guard {
        Protection::new(
            "/Users/me",
            "/Users/me/Library/Application Support/AucepsDisk",
        )
        .check_path(path)
    }

    #[test]
    fn locks_system_and_container_folders() {
        for p in [
            "/",
            "/System/Library",
            "/usr/bin/git",
            "/Users",
            "/Users/me",
            "/USERS/ME",
            "/Library",
            "/Applications",
            "/private/var/db",
            "/Users/me/Library",
            "/Users/me/Documents",
            "/Users/me/library/caches",
            "/Volumes/T7",
            "/opt/homebrew",
            "/opt",
            "relative/path",
            "/Users/me/x/../../me",
            "/System/Volumes/Data",
            "/System/Volumes/Data/Users/me",
            "/System/Volumes/Data/macOS Install Data",
            "/Users/me/.config",
            "/Users/me/.local",
            "/Users/me/Library/Application Support/AucepsDisk/state.json",
        ] {
            assert!(
                matches!(guard(p), Guard::Locked(_)),
                "{p} should be locked, got {:?}",
                guard(p)
            );
        }
    }

    #[test]
    fn protects_private_data() {
        for p in [
            "/Users/me/.ssh",
            "/Users/me/.ssh/id_ed25519",
            "/Users/me/Library/Keychains/login.keychain-db",
            "/Users/me/Library/Application Support/Google",
            "/Users/me/Library/Messages/chat.db",
            "/Volumes/T7/Old.photoslibrary/originals",
            "/Users/other/Documents/x",
            "/Volumes/T7/Backup/me/.ssh/id_rsa",
            "/Volumes/T7/Backup/me/Library/Messages",
        ] {
            assert!(
                matches!(guard(p), Guard::Protected(_)),
                "{p} should be protected, got {:?}",
                guard(p)
            );
        }
    }

    #[test]
    fn leaves_ordinary_items_open() {
        for p in [
            "/Users/me/Code/app/node_modules",
            "/Users/me/Library/Caches/Homebrew",
            "/Applications/iMovie.app",
            "/System/Volumes/Data/Users/me/Downloads/a.dmg",
            "/Library/Application Support/Vendor",
            "/opt/homebrew/lib/python3.11",
            "/Volumes/T7/Games",
            "/Users/me/Library/Mailbox Tool",
            "/Users/me/Code/app/.claude/worktrees/a",
        ] {
            assert_eq!(guard(p), Guard::Open, "{p}");
        }
    }
}
