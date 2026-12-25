# AucepsDisk

A disk space viewer for macOS that also tells you what you can delete. It scans a drive, draws it as a ring chart, scores each deletable item with visible reasons, and collects what you pick in a delete area. An AI agent can study the scan over MCP and fill the delete area for you. Only you can delete.

It needs macOS 14 or later on Apple silicon.

## What it does

- **Scan.** Reads the startup drive, an external drive or one folder. 4.5 million files took 48 seconds on an M1 Pro.
- **Chart.** Shows five levels of folders. Color it by file type or by how safe each item is to delete.
- **Suggestions.** Finds caches, unused project dependencies, build output, idle git worktrees, data from removed apps, old installers, logs and more. Fixed rules give each item a score from 0 to 100 and list every reason. 80 or higher is safe, 40 to 79 needs a review.
- **Real sizes.** Package managers often store one copy of a file for many projects. AucepsDisk shows the listed size and the space you get back.
- **Delete area.** Drag files, folders, chart pieces, whole suggestion groups or items from Finder into it. Then move them to the Trash, delete them, or move them to another drive. A move compares every file with the original before it removes anything.
- **Keep list.** Items you mark as Keep are never suggested again.

## Safety

- Personal folders, keys, mail, photo libraries and app data need an extra tick before you can delete them. AucepsDisk refuses to delete parts of macOS.
- It warns about files that a running program or a configured tool uses, and about git work that you haven't committed or pushed.
- It checks each item again right before deleting. If a different file is at that path by then, it skips the item.
- It deletes only the items you saw in the confirmation window, even if an agent adds more meanwhile.
- Items that need an admin password go through the macOS password prompt, which asks again for each batch.

## Download

1. Download the disk image from the [latest release](https://github.com/caspar000/auceps-disk/releases/latest), open it and drag AucepsDisk into Applications.
2. Open AucepsDisk. macOS refuses the first time, because Apple hasn't checked the app. Click Done.
3. Go to System Settings > Privacy & Security, scroll down and click **Open Anyway** next to AucepsDisk.

The app then shows how to turn on [Full Disk Access](#full-disk-access). You have to do both again after you install a newer release, because macOS sees each download as a new app.

## Build it yourself

You need [Rust](https://rustup.rs), [bun](https://bun.sh) and the Xcode command line tools.

```sh
bun install
bun tauri build
cp -R target/release/bundle/macos/AucepsDisk.app /Applications/
```

To sign the app, set `APPLE_SIGNING_IDENTITY` to a certificate from `security find-identity -v -p codesigning` before you build. macOS then remembers the access you grant when you install a new build.

To make the disk image for a release, run `sh scripts/release.sh`. It leaves out your certificate and the paths on your Mac.

## Full Disk Access

The app asks for Full Disk Access when you first open it and shows the steps. macOS has no pop-up for this access, so you turn it on once in System Settings > Privacy & Security > Full Disk Access. On macOS 27.3 and later:

1. Click **+** and pick AucepsDisk in Applications.
2. Choose **Bypass System Protections**. "Choose Folders" gives only part of the access.
3. Click OK for each kind of data, then **Turn On Full Disk Access**.

Without it, macOS asks about one folder after another and hides some of them from the scan.

## Connect an agent

Run this once for Claude Code:

```sh
claude mcp add --scope user aucepsdisk -- /Applications/AucepsDisk.app/Contents/MacOS/auceps-mcp
```

Other MCP clients can start the same program without arguments. Keep AucepsDisk open, then ask something like "Look through my disk with aucepsdisk and prepare what I can safely delete".

The agent can scan, browse, search, read the reasons behind each score, leave an opinion, and add items to the delete area with a reason. It has no tool that deletes. It can't add items that are protected, in use, on your Keep list or that hold unsaved git work. It can read the first 4 KB of common text files, but not in private folders. The Agent button in the app shows what it did and turns its access off.

File names, and any text the agent reads, go to your agent's provider. AucepsDisk itself makes no network connections.

## Your data

Everything is in `~/Library/Application Support/AucepsDisk`, readable only by you: settings and the delete area in `state.json`, the last scan in `last-scan.bin`, and past deletions in `history.jsonl`.

## Development

| Path | What it holds |
| --- | --- |
| `crates/core` | Scanner, safety rules, deletion and agent socket |
| `crates/mcp` | The MCP helper that agents start |
| `src-tauri` | The macOS app |
| `src` | The window, in React |

```sh
cargo test && cargo clippy --all-targets
bun run typecheck && bun run lint && bun run test
```

## License

MIT
