#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod history;
mod monitor;
mod process;

use monitor::{Monitor, Snapshot};
use tauri::image::Image;
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt;

#[tauri::command]
fn snapshot(
    monitor: State<'_, Monitor>,
    tray: State<'_, TrayAvailable>,
) -> Result<Snapshot, String> {
    monitor.snapshot(tray.0)
}

#[tauri::command]
async fn start_meter(elevated: bool, monitor: State<'_, Monitor>) -> Result<(), String> {
    monitor.start(elevated, || {})
}

#[tauri::command]
fn autostart(app: AppHandle) -> Result<bool, String> {
    app.autolaunch()
        .is_enabled()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn set_autostart(enabled: bool, app: AppHandle) -> Result<bool, String> {
    if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    }
    .map_err(|error| error.to_string())?;
    autostart(app)
}

#[tauri::command]
fn open_reference(name: &str) -> Result<(), String> {
    let url = match name {
        "geo" => "https://db-ip.com/db/download/ip-to-country-lite",
        "license" => "https://creativecommons.org/licenses/by/4.0/",
        "npcap" => "https://npcap.com/#download",
        _ => return Err("Неизвестная ссылка".into()),
    };
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|error| error.to_string())
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        {
            // All entry points (menu bar, Dock, second launch, permission
            // request) must restore the app in the macOS switcher.
            if let Err(error) = app.set_activation_policy(tauri::ActivationPolicy::Regular) {
                eprintln!("Не удалось вернуть Traffik в Dock. {error}");
            }
            let _ = app.show();
        }
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text("open", "Показать статистику")
        .separator()
        .text("exit", "Завершить Traffik")
        .build()?;
    let tray = TrayIconBuilder::with_id("traffik")
        .menu(&menu)
        .tooltip("Traffik · Статистика трафика")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_window(app),
            "exit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(icon.app_handle());
            }
        });
    #[cfg(target_os = "macos")]
    let tray = tray.icon_templated(Image::from_bytes(include_bytes!("../icons/tray.png"))?);
    #[cfg(not(target_os = "macos"))]
    let tray = tray.icon(Image::from_bytes(include_bytes!("../icons/32x32.png"))?);
    tray.build(app)?;
    Ok(())
}

struct TrayAvailable(bool);

fn main() {
    let background_requested = std::env::args_os().any(|argument| argument == "--background");
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(!background_requested);

    let app = builder
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_window(app)
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--background")
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            snapshot,
            start_meter,
            autostart,
            set_autostart,
            open_reference,
            quit,
        ])
        .setup(move |app| {
            let tray_available = match create_tray(app.handle()) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("Системный трей недоступен. {error}");
                    false
                }
            };
            app.manage(TrayAvailable(tray_available));

            let background = tray_available && background_requested;
            let monitor = Monitor::new(&app.path().app_local_data_dir()?)?;
            let handle = app.handle().clone();
            monitor
                .start(false, move || {
                    // Do not leave an unattended login silently counting nothing.
                    if background {
                        show_window(&handle);
                    }
                })
                .map_err(std::io::Error::other)?;
            app.manage(monitor);

            if !background {
                show_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<TrayAvailable>().0
            {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    eprintln!("Не удалось скрыть окно Traffik. {error}");
                    #[cfg(target_os = "macos")]
                    return;
                }

                // Losing focus, switching Spaces and minimising are not closes.
                #[cfg(target_os = "macos")]
                if let Err(error) = window
                    .app_handle()
                    .set_activation_policy(tauri::ActivationPolicy::Accessory)
                {
                    eprintln!("Не удалось скрыть Traffik из Dock. {error}");
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Не удалось запустить Traffik");

    // Configure a login launch before the macOS event loop starts. If the
    // tray is unavailable or access is needed, show_window promotes the app.
    #[cfg(target_os = "macos")]
    let app = {
        let mut app = app;
        if background_requested {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
        }
        app
    };

    app.run(|app, event| match event {
        RunEvent::Exit => app.state::<Monitor>().shutdown(),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(app),
        _ => {}
    });
}
