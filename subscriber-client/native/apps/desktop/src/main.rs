//! Stargrain desktop: a tray app for Windows and macOS (Linux provisional) on the shared core.
//! Design: docs/architecture/native-clients.md §6.
//!
//! Phase 1 shows the extension popup's panel (last result, your total, More detail, Test button,
//! Core address) and runs the local gateway. It works out of the box: the gateway is on unless the
//! user switches it off, the app starts at login, and installed coding tools (Claude Code, Codex
//! CLI, Gemini CLI) are connected to it automatically, each with its own off switch in the panel.
//! Native-app capture (accessibility adapters) arrives in Phase 2.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core_thread;
mod tray;

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use serde_json::{json, Value};
use stargrain_core::store::FileStore;
use stargrain_gateway::connect::{self, State, Tool, ToolStatus};
use stargrain_gateway::{default_routes, Config, Gateway, DEFAULT_PORT};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
#[cfg(target_os = "macos")]
use tauri::RunEvent;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

use core_thread::Msg;

struct AppState {
    core: Mutex<Sender<Msg>>,
    gateway: Mutex<Option<Gateway>>,
}

/// Ask the core thread something and wait for the answer, off the UI thread.
async fn ask<T: Send + 'static>(
    app: &AppHandle,
    make: impl FnOnce(Sender<T>) -> Msg + Send + 'static,
) -> Result<T, String> {
    let core = app
        .state::<AppState>()
        .core
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = channel();
        core.send(make(tx))
            .map_err(|_| "core thread stopped".to_string())?;
        rx.recv().map_err(|_| "core thread stopped".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn gateway_info(app: &AppHandle) -> Value {
    let state = app.state::<AppState>();
    let gw = state.gateway.lock().expect("gateway lock");
    match gw.as_ref() {
        Some(g) => json!({"running": true, "port": g.port, "health": g.health()}),
        None => json!({"running": false, "port": DEFAULT_PORT}),
    }
}

#[tauri::command]
async fn panel_state(app: AppHandle) -> Result<Value, String> {
    let mut v = ask(&app, Msg::Panel).await?;
    v["gateway"] = gateway_info(&app);
    Ok(v)
}

#[tauri::command]
async fn summary(app: AppHandle) -> Result<Value, String> {
    ask(&app, Msg::Summary).await
}

#[tauri::command]
async fn send_test(app: AppHandle) -> Result<Value, String> {
    ask(&app, Msg::Test).await
}

#[tauri::command]
async fn set_core(app: AppHandle, url: String) -> Result<String, String> {
    ask(&app, move |tx| Msg::SetCore(url, tx)).await?
}

/// Switch the gateway on or off; returns how to point apps at it.
#[tauri::command]
async fn set_gateway(app: AppHandle, on: bool) -> Result<Value, String> {
    let state = app.state::<AppState>();
    state
        .core
        .lock()
        .map_err(|e| e.to_string())?
        .send(Msg::SetGatewayEnabled(on))
        .map_err(|e| e.to_string())?;
    if on {
        start_gateway(&app).await?;
    } else if let Some(g) = state.gateway.lock().map_err(|e| e.to_string())?.take() {
        g.shutdown();
    }
    sync_tools(&app).await?;
    gateway_setup(app).await
}

fn gateway_base() -> String {
    format!("http://127.0.0.1:{DEFAULT_PORT}")
}

/// Connect every installed coding tool the user hasn't switched off, and disconnect the rest (all
/// of them while the gateway is off). Runs at every launch, so a new token or a newly installed
/// tool is picked up.
async fn sync_tools(app: &AppHandle) -> Result<Vec<ToolStatus>, String> {
    let (enabled, token) = ask(app, Msg::GatewayConfig).await?;
    let off = ask(app, Msg::ToolsOff).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let home = connect::home_dir().ok_or("Can't find your home folder.")?;
        let base = gateway_base();
        Ok(Tool::ALL
            .into_iter()
            .map(|t| {
                let result = if enabled && !off.iter().any(|o| o == t.id()) {
                    connect::connect(t, &home, &base, &token)
                } else {
                    connect::disconnect(t, &home, &base)
                };
                result.unwrap_or_else(|e| ToolStatus {
                    state: State::Unreadable(e.to_string()),
                    ..connect::status(t, &home, &base)
                })
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where each coding tool stands, plus whether the user switched it off.
#[tauri::command]
async fn tools(app: AppHandle) -> Result<Value, String> {
    let off = ask(&app, Msg::ToolsOff).await?;
    let home = connect::home_dir().ok_or("Can't find your home folder.")?;
    let base = gateway_base();
    let list: Vec<Value> = Tool::ALL
        .into_iter()
        .map(|t| {
            let mut v = json!(connect::status(t, &home, &base));
            v["off"] = json!(off.iter().any(|o| o == t.id()));
            v
        })
        .collect();
    Ok(json!(list))
}

/// The panel's per-tool switch.
#[tauri::command]
async fn set_tool(app: AppHandle, id: String, on: bool) -> Result<Value, String> {
    Tool::from_id(&id).ok_or_else(|| format!("unknown tool {id:?}"))?;
    let core = app
        .state::<AppState>()
        .core
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    core.send(Msg::SetToolOff(id, !on))
        .map_err(|e| e.to_string())?;
    sync_tools(&app).await?;
    tools(app).await
}

/// The settings to copy into an app or a tool to use the gateway.
#[tauri::command]
async fn gateway_setup(app: AppHandle) -> Result<Value, String> {
    let (_, token) = ask(&app, Msg::GatewayConfig).await?;
    let info = gateway_info(&app);
    let base = format!("http://127.0.0.1:{}", info["port"]);
    Ok(json!({"gateway": info, "setup": stargrain_gateway::setup(&base, &token)}))
}

async fn start_gateway(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.gateway.lock().map_err(|e| e.to_string())?.is_some() {
        return Ok(());
    }
    let (_, token) = ask(app, Msg::GatewayConfig).await?;
    let core = state.core.lock().map_err(|e| e.to_string())?.clone();
    let (usage_tx, usage_rx) = channel();
    std::thread::spawn(move || {
        for u in usage_rx {
            if core.send(Msg::Usage(u)).is_err() {
                return;
            }
        }
    });
    let config = Config {
        port: DEFAULT_PORT,
        routes: default_routes(),
        otlp_token: Some(token),
    };
    let (gw, serve) = Gateway::bind(config, usage_tx)
        .map_err(|e| format!("Can't start the gateway on port {DEFAULT_PORT}: {e}"))?;
    std::thread::spawn(serve);
    *state.gateway.lock().map_err(|e| e.to_string())? = Some(gw);
    Ok(())
}

fn show_panel(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("panel") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    let store = FileStore::open(stargrain_platform::state_path())
        .unwrap_or_else(|e| panic!("Stargrain can't open its state file: {e}"));
    let (core_tx, core_rx) = channel::<Msg>();

    tauri::Builder::default()
        .manage(AppState {
            core: Mutex::new(core_tx.clone()),
            gateway: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            panel_state,
            summary,
            send_test,
            set_core,
            set_gateway,
            gateway_setup,
            tools,
            set_tool
        ])
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(move |app| {
            // A normal app on macOS (Dock icon, Cmd-Tab), not menu-bar only: people switch to
            // another app and need a way back. Clicking the Dock icon reopens the panel (below).
            let open = MenuItem::with_id(app, "open", "Open Stargrain", true, None::<&str>)?;
            let test = MenuItem::with_id(app, "test", "Send test", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Stargrain", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&open, &test, &PredefinedMenuItem::separator(app)?, &quit],
            )?;
            TrayIconBuilder::with_id("main")
                .icon(tray::sparkle("#8aa397"))
                .tooltip("Stargrain")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_panel(app),
                    "test" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = ask(&app, Msg::Test).await;
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_panel(tray.app_handle());
                    }
                })
                .build(app)?;

            // The core thread updates the tray and tells the panel to redraw when results change.
            let handle = app.handle().clone();
            let on_change: core_thread::OnChange = Box::new(move |badge| {
                if let Some(tray) = handle.tray_by_id("main") {
                    let (text, color) = badge.unwrap_or_else(|| (String::new(), "#8aa397".into()));
                    let _ = tray.set_icon(Some(tray::sparkle(&color)));
                    let _ = tray.set_tooltip(Some(if text.is_empty() {
                        "Stargrain".to_owned()
                    } else {
                        format!("Stargrain: {text}")
                    }));
                    // The code next to the icon (macOS menu bar, Linux panels); Windows has no tray titles.
                    #[cfg(not(target_os = "windows"))]
                    let _ = tray.set_title(Some(&text));
                }
                let _ = handle.emit("stargrain://updated", ());
            });
            std::thread::spawn(move || core_thread::run(store, core_rx, on_change));

            // For development and screenshots: open the panel at start.
            if std::env::var_os("STARGRAIN_SHOW_PANEL").is_some() {
                show_panel(app.handle());
            }

            // Start the gateway (on unless the user switched it off) and connect the coding tools.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Ok((true, _)) = ask(&handle, Msg::GatewayConfig).await {
                    if let Err(e) = start_gateway(&handle).await {
                        eprintln!("{e}");
                    }
                }
                // Start at login, set once on first run so a user who turns it off in System
                // Settings (or Windows' Startup apps) stays off. Release builds only, so
                // development builds don't register themselves.
                if !cfg!(debug_assertions)
                    && ask(&handle, |tx| Msg::FirstRun("autostart", tx)).await == Ok(true)
                {
                    use tauri_plugin_autostart::ManagerExt;
                    if let Err(e) = handle.autolaunch().enable() {
                        eprintln!("Can't set Stargrain to start at login: {e}");
                    }
                }
                // Look again every few minutes, so a tool installed after Stargrain (or a settings
                // file the tool rewrote) is connected without a restart. Files are only written
                // when something changed.
                let mut last = String::new();
                loop {
                    let now = match sync_tools(&handle).await {
                        Ok(list) => serde_json::to_string(&list).unwrap_or_default(),
                        Err(e) => e,
                    };
                    if now != last {
                        let _ = handle.emit("stargrain://updated", ());
                        last = now;
                    }
                    let _ = tauri::async_runtime::spawn_blocking(|| {
                        std::thread::sleep(std::time::Duration::from_secs(120))
                    })
                    .await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the panel hides it; the app keeps running in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("Stargrain failed to start")
        .run(|_app, _event| {
            // Clicking the Dock icon (macOS) brings the panel back, even after it was closed.
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = _event {
                show_panel(_app);
            }
            // Closing the panel only hides it (above), so the app keeps running in the tray; Cmd-Q,
            // the Dock's Quit and "Quit Stargrain" in the tray menu end it.
        });
}
