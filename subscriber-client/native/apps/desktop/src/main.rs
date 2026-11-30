//! Stargrain desktop: a tray app for Windows and macOS (Linux provisional) on the shared core.
//! Design: docs/architecture/native-clients.md §6.
//!
//! Phase 1 shows the extension popup's panel (last result, your total, More detail, Test button,
//! Core address) and runs the local gateway when the user switches it on. Native-app capture
//! (accessibility adapters) arrives in Phase 2.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core_thread;
mod tray;

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use serde_json::{json, Value};
use stargrain_core::store::FileStore;
use stargrain_gateway::{default_routes, Config, Gateway, DEFAULT_PORT};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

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
    gateway_setup(app).await
}

/// The settings to copy into an app or a tool to use the gateway.
#[tauri::command]
async fn gateway_setup(app: AppHandle) -> Result<Value, String> {
    let (_, token) = ask(&app, Msg::GatewayConfig).await?;
    let info = gateway_info(&app);
    let base = format!("http://127.0.0.1:{}", info["port"]);
    Ok(json!({
        "gateway": info,
        "apps": [
            {"name": "Anthropic API", "setting": format!("ANTHROPIC_BASE_URL={base}/anthropic")},
            {"name": "OpenAI API", "setting": format!("OPENAI_BASE_URL={base}/openai/v1"), "note": "Streams are measured only with stream_options.include_usage."},
            {"name": "Gemini API", "setting": format!("{base}/gemini"), "note": "Set as the client's base URL."},
            {"name": "Ollama", "setting": format!("{base}/ollama")},
        ],
        "claude_code": [
            "CLAUDE_CODE_ENABLE_TELEMETRY=1",
            "OTEL_LOGS_EXPORTER=otlp",
            "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL=http/json",
            format!("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT={base}/v1/logs"),
            format!("OTEL_EXPORTER_OTLP_LOGS_HEADERS=Authorization=Bearer {token}"),
        ],
        "claude_code_note": "Use this or ANTHROPIC_BASE_URL for Claude Code, not both, or its usage is counted twice.",
    }))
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
            gateway_setup
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let open = MenuItem::with_id(app, "open", "Open Stargrain", true, None::<&str>)?;
            let test = MenuItem::with_id(app, "test", "Send test", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Stargrain", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&open, &test, &PredefinedMenuItem::separator(app)?, &quit],
            )?;
            TrayIconBuilder::with_id("main")
                .icon(tray::dot("#8aa397"))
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
                    let _ = tray.set_icon(Some(tray::dot(&color)));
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

            // Restart the gateway if the user left it on.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Ok((true, _)) = ask(&handle, Msg::GatewayConfig).await {
                    if let Err(e) = start_gateway(&handle).await {
                        eprintln!("{e}");
                    }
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
        .run(|_app, event| {
            if let RunEvent::ExitRequested {
                api, code: None, ..
            } = event
            {
                api.prevent_exit();
            }
        });
}
