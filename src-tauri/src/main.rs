#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;

use api::App;
use liberty_core::{notices::Notices, Stack};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Once},
    time::Duration,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_notification::NotificationExt;

#[tauri::command]
async fn api(app: AppHandle, state: State<'_, Arc<App>>, method: String, args: Value) -> Result<Value, String> {
    let state = state.inner().clone();
    if method == "test_notification" {
        notify(&app, &state, "Liberty", "Notifications work.");
        return Ok(Value::Null);
    }
    // Server control and queries block, so keep them off the UI thread.
    let handle = app.clone();
    let updating = method == "update_install";
    let result = tauri::async_runtime::spawn_blocking(move || {
        state
            .call(&method, &args, &|event| {
                let _ = app.emit("progress", event);
            })
            .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?;
    if updating && result.is_ok() {
        shut_down(handle, true);
    }
    result
}

fn notify(app: &AppHandle, state: &App, title: &str, body: &str) {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| state.stack.register_notifications(&app.config().identifier));
    let _ = app.notification().builder().title(title).body(body).show();
}

fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."))
}

fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Stop the servers, then quit, or start again as the freshly installed version.
fn shut_down(app: AppHandle, restart: bool) {
    std::thread::spawn(move || {
        let state = app.state::<Arc<App>>().inner().clone();
        // A database that will not stop cleanly is left running rather than killed.
        state.stack.stop_all();
        liberty_core::control::close(&state.stack.root);
        if restart {
            app.request_restart();
        } else {
            app.exit(0);
        }
    });
}

fn main() {
    let root = std::env::var_os("LIBERTY_ROOT").map(PathBuf::from).unwrap_or_else(exe_dir);
    let stack = match Stack::open(root) {
        Ok(stack) => stack,
        Err(e) => {
            liberty_core::util::command("mshta")
                .arg(format!(
                    "javascript:alert('Liberty could not start: {}');close()",
                    format!("{e:#}").replace(['\'', '\\', '\n', '\r'], " ")
                ))
                .status()
                .ok();
            std::process::exit(1);
        }
    };
    let state = Arc::new(App {
        stack,
        helper: exe_dir().join("hosts-helper.exe"),
        running: Default::default(),
        stopping: Default::default(),
    });

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(state.clone())
        .invoke_handler(tauri::generate_handler![api])
        .setup(move |app| {
            let open = MenuItem::with_id(app, "open", "Open Liberty", true, None::<&str>)?;
            let start = MenuItem::with_id(app, "start", "Start all", true, None::<&str>)?;
            let stop = MenuItem::with_id(app, "stop", "Stop all", true, None::<&str>)?;
            let exit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &start, &stop, &exit])?;
            let mut tray = TrayIconBuilder::new()
                .tooltip("Liberty")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let state = app.state::<Arc<App>>().inner().clone();
                    match event.id().as_ref() {
                        "open" => show(app),
                        "start" => {
                            std::thread::spawn(move || state.stack.start_all());
                        }
                        "stop" => {
                            std::thread::spawn(move || state.stack.stop_all());
                        }
                        "quit" => shut_down(app.clone(), false),
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left, button_state: MouseButtonState::Up, ..
                    } = event
                    {
                        show(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            // For liberty-cli and the MCP server. The window works without it.
            let remote = state.clone();
            let handler = move |method: &str, args: &Value| remote.call(method, args, &|_| {});
            if let Err(e) = liberty_core::control::serve(&state.stack.root, Arc::new(handler)) {
                eprintln!("command line access is off: {e:#}");
            }

            let watcher = state.clone();
            std::thread::spawn(move || loop {
                watcher.stack.services.tick();
                std::thread::sleep(Duration::from_secs(2));
            });
            // Its own thread: a slow Mailpit must not delay restarting a crashed worker.
            let teller = state.clone();
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut seen = Notices::default();
                loop {
                    for notice in teller.stack.notices(&mut seen) {
                        notify(&handle, &teller, &notice.title, &notice.body);
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            });
            if state.stack.settings().autostart {
                let starter = state.clone();
                std::thread::spawn(move || starter.stack.start_all());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("could not start the window");
}
