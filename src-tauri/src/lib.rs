pub mod commands;
pub mod db;
pub mod engine;
pub mod models;
pub mod server;

use db::Db;
use engine::DownloadManager;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            let db_path = data_dir.join("boltget.sqlite3");
            let db = Db::open(&db_path)?;

            let default_downloads = dirs::download_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .to_string_lossy()
                .to_string();

            let manager = DownloadManager::new(db, app.handle().clone(), default_downloads)?;
            let settings = manager.get_settings()?;
            let bridge_port = settings.bridge_port;

            // Start local Axum bridge server for the Chrome/Edge MV3 extension.
            let server_mgr = manager.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = server::start_bridge_server(server_mgr, bridge_port).await {
                    eprintln!("BoltGet bridge server error on port {bridge_port}: {e}");
                }
            });

            app.manage(manager);

            // Build System Tray icon & menu.
            let show_item = MenuItem::with_id(app, "show", "Show Snabb", true, None::<&str>)?;
            let pause_all_item = MenuItem::with_id(app, "pause_all", "Pause All", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit Snabb", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &pause_all_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&tray_menu)
                .tooltip("Snabb Download Manager")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "pause_all" => {
                        if let Some(mgr) = app.try_state::<DownloadManager>() {
                            mgr.pause_all();
                        }
                    }
                    "quit" => {
                        if let Some(mgr) = app.try_state::<DownloadManager>() {
                            mgr.pause_all();
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            // Minimize to system tray instead of exiting on close.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_downloads,
            commands::probe_url,
            commands::add_download,
            commands::pause_download,
            commands::resume_download,
            commands::pause_all_downloads,
            commands::delete_download,
            commands::get_settings,
            commands::update_settings,
            commands::get_bridge_status,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Snabb");
}
