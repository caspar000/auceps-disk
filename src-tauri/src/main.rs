mod quick_look;

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use auceps_core::agent;
use auceps_core::service::{Service, has_full_disk_access};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};

type App<'a> = State<'a, Arc<Service>>;

#[tauri::command(async)]
fn call(app: App, method: &str, params: Value) -> Result<Value, String> {
    app.call(method, params)
}

#[tauri::command(async)]
fn reveal(path: &str) -> Result<(), String> {
    if !path.starts_with('/') {
        return Err("Not a full path".into());
    }
    let status = Command::new("/usr/bin/open")
        .args(["-R", "--", path])
        .status();
    status.map_err(|e| e.to_string()).and_then(|s| {
        if s.success() {
            Ok(())
        } else {
            Err("Finder couldn't show it".into())
        }
    })
}

/// macOS has no prompt for Full Disk Access. Before 27.3 it adds an app to the list in
/// System Settings once the app tries to read something that only this access unlocks.
fn ask_for_listing(home: &str) {
    for folder in [
        "Safari",
        "Mail",
        "Messages",
        "Application Support/com.apple.TCC",
    ] {
        let _ = std::fs::read_dir(format!("{home}/Library/{folder}"));
    }
    let _ = std::fs::File::open(format!("{home}/Library/Safari/Bookmarks.plist"));
}

#[tauri::command(async)]
fn open_access_settings() -> Result<(), String> {
    Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AllFiles")
        .status()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Since macOS 27.3 the user has to add the app to the list and confirm more steps.
#[tauri::command(async)]
fn must_add_by_hand() -> bool {
    let out = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output();
    let text = out.map_or(String::new(), |o| {
        String::from_utf8_lossy(&o.stdout).into_owned()
    });
    let mut parts = text.trim().split('.').map(|n| n.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (27, 3)
}

/// New access can need a new process.
#[tauri::command(async)]
fn reopen(app: AppHandle) -> Result<(), String> {
    Command::new("/usr/bin/open")
        .arg("-n")
        .arg(bundle().ok_or("Not running from an app")?)
        .status()
        .map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn quick_look(app: AppHandle, path: String) -> Result<(), String> {
    app.run_on_main_thread(move || quick_look::toggle(&path))
        .map_err(|e| e.to_string())
}

/// Hands a drag that left the window over to macOS, so it can end in Finder.
#[tauri::command]
fn drag_out(window: WebviewWindow, path: String) -> Result<(), String> {
    let icon = include_bytes!("../icons/32x32.png").to_vec();
    let handle = window.clone();
    window
        .run_on_main_thread(move || {
            let item = drag::DragItem::Files(vec![path.into()]);
            let _ = drag::start_drag(
                &handle,
                item,
                drag::Image::Raw(icon),
                |_, _| {},
                drag::Options::default(),
            );
        })
        .map_err(|e| e.to_string())
}

/// Path of the MCP helper, for the setup command shown in Settings.
#[tauri::command]
fn helper_path() -> Option<String> {
    let path = std::env::current_exe().ok()?.with_file_name("auceps-mcp");
    path.exists().then(|| path.to_string_lossy().into_owned())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let home = std::env::var("HOME")?;
            let data = std::path::Path::new(&home).join("Library/Application Support/AucepsDisk");
            if !has_full_disk_access() {
                ask_for_listing(&home);
            }
            let handle = app.handle().clone();
            let service = Service::new(&home, &data, move || {
                let _ = handle.emit("changed", ());
            })?;
            service.load_last_scan();
            agent::listen(service.clone())?;
            app.manage(service);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Quitting halfway through a deletion would leave its record incomplete.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<Arc<Service>>().is_deleting()
            {
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            call,
            reveal,
            open_access_settings,
            must_add_by_hand,
            reopen,
            quick_look,
            drag_out,
            helper_path
        ])
        .run(tauri::generate_context!())
        .expect("AucepsDisk couldn't start");
}
