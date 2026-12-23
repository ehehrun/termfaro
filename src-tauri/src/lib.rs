mod app_identity;
#[cfg(target_os = "macos")]
mod apple_peer;
mod askpass;
mod cloud_sync;
mod connection_logs;
mod credentials;
mod crypto;
mod device_keys;
mod dock_menu;
mod external_links;
mod files;
mod fonts;
mod health_collect;
mod health_scan;
mod host_os;
#[cfg(unix)]
mod jumpserver;
mod keychain_store;
mod known_hosts;
mod legacy_instance;
mod login_banner;
mod mobile_transfer;
mod models;
mod mouse_highlight;
mod process_cwd;
mod profile_items;
mod profiles;
mod serial;
mod session_biometrics;
mod session_pin;
mod session_windows;
mod shell_integration;
mod ssh_config;
mod ssh_ready;
mod ssh_runtime;
mod startup_command;
mod storage;
mod storage_files;
mod storage_transaction;
mod telnet;
mod terminal;
mod terminal_events;
mod terminal_process;
mod vault;
mod vnc;
mod workspace_open;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "macos")]
use tauri::Emitter;
use tauri::Manager;

pub use askpass::run_helper as run_askpass_helper;

static APP_READY: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "macos")]
static QUIT_AFTER_MAIN_CLOSE: AtomicBool = AtomicBool::new(false);

fn report_startup_error(message: &str) {
    eprintln!("Termfaro startup: {message}");
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    rfd::MessageDialog::new()
        .set_title("Termfaro 启动失败")
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
}

#[tauri::command]
async fn read_ssh_config() -> Result<Option<String>, String> {
    let selected = rfd::AsyncFileDialog::new()
        .set_title("导入 OpenSSH 配置")
        .pick_file()
        .await;
    let Some(file) = selected else {
        return Ok(None);
    };
    let mut content = String::new();
    std::fs::File::open(file.path())
        .map_err(|error| error.to_string())?
        .take(1_048_577)
        .read_to_string(&mut content)
        .map_err(|error| error.to_string())?;
    if content.len() > 1_048_576 {
        return Err("SSH 配置文件不能超过 1 MiB".into());
    }
    Ok(Some(content))
}

#[tauri::command]
async fn open_session_security_settings(window: tauri::WebviewWindow) -> Result<(), String> {
    let app = window.app_handle().clone();
    app.state::<session_windows::SessionWindows>()
        .owner(window.label())?;
    tauri::async_runtime::spawn_blocking(move || session_windows::show_main_window(&app, true))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn open_local_network_settings(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请在主窗口打开本地网络设置。".into());
    }
    #[cfg(target_os = "macos")]
    {
        tauri::async_runtime::spawn_blocking(|| {
            let result = std::process::Command::new("/usr/bin/open")
                .args(["-b", "com.apple.systempreferences"])
                .output()
                .map_err(|error| format!("无法打开 macOS 系统设置：{error}"))?;
            if !result.status.success() {
                return Err(format!(
                    "无法打开 macOS 系统设置（{}）：{}",
                    result.status,
                    String::from_utf8_lossy(&result.stderr).trim()
                ));
            }
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    Err("此操作仅支持 macOS。".into())
}

pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            workspace_open::enqueue(
                app,
                workspace_open::argument_paths(
                    args.into_iter().map(PathBuf::from),
                    Some(Path::new(&cwd)),
                ),
            );
            if !APP_READY.load(Ordering::Acquire) {
                return;
            }
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = session_windows::show_main_window(&app, false) {
                    eprintln!("Termfaro window focus: {error}");
                }
            });
        }))
        // WebView creation can create app-local data; move existing stores before windows exist.
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("identity-migration")
                .setup(|app, _| {
                    app_identity::migrate(app).map_err(|error| std::io::Error::other(error).into())
                })
                .build(),
        )
        .setup(|app| {
            ssh_runtime::initialize(app.handle())
                .and_then(|()| credentials::cleanup_runtime_keys(app.handle()))
                .and_then(|()| terminal::cleanup_runtime_user_configs(app.handle()))
                .and_then(|()| dock_menu::initialize(app.handle()))
                .map_err(|error| {
                    report_startup_error(&error);
                    std::io::Error::other(error)
                })?;
            APP_READY.store(true, Ordering::Release);
            Ok(())
        })
        .manage(terminal::Sessions::default())
        .manage(session_windows::SessionWindows::default())
        .manage(serial::SerialSessions::default())
        .manage(telnet::TelnetSessions::default())
        .manage(vnc::VncSessions::default())
        .manage(files::Files::default())
        .manage(health_scan::HealthScans::default())
        .manage(profiles::Profiles::default())
        .manage(workspace_open::Requests::default())
        .manage(dock_menu::Requests::default())
        .invoke_handler(tauri::generate_handler![
            dock_menu::claim_dock_local_terminal_request,
            dock_menu::set_dock_local_terminal_title,
            mouse_highlight::apply_mouse_highlight,
            mobile_transfer::get_transfer_addresses,
            mobile_transfer::start_device_transfer,
            mobile_transfer::approve_device_transfer,
            mobile_transfer::cancel_device_transfer,
            profiles::list_profiles,
            profiles::create_profile,
            profiles::switch_profile,
            profiles::send_profile_items,
            profiles::list_profile_inbox,
            profiles::accept_profile_items,
            profiles::discard_profile_items,
            storage::workspace_exists,
            storage::bootstrap_app_storage,
            storage::recover_legacy_storage,
            storage::migrate_legacy_storage,
            storage::get_data_directory,
            storage::pick_data_directory,
            storage::set_data_directory,
            storage::configure_storage,
            storage::open_data_directory,
            storage::load_workspace,
            storage::save_workspace,
            storage::load_preferences,
            storage::save_preferences,
            storage::load_session_restore,
            storage::save_session_restore,
            fonts::list_system_fonts,
            fonts::list_imported_fonts,
            fonts::import_font,
            fonts::imported_font_path,
            storage::export_workspace,
            storage::pick_workspace_import,
            workspace_open::claim_workspace_import,
            storage::import_workspace,
            storage::cancel_workspace_import,
            session_pin::save_session_pin,
            session_pin::verify_session_pin,
            session_biometrics::session_unlock_methods,
            session_biometrics::session_lock_settings,
            session_biometrics::set_session_lock_mode,
            session_biometrics::authenticate_session_biometrics,
            open_session_security_settings,
            open_local_network_settings,
            storage::pick_identity_file,
            storage::load_vault_config,
            storage::save_vault_config,
            cloud_sync::load_cloud_sync_folders,
            cloud_sync::load_cloud_sync_enabled,
            cloud_sync::set_cloud_sync_enabled,
            cloud_sync::pick_cloud_sync_folder,
            cloud_sync::list_cloud_sync_snapshots,
            cloud_sync::check_cloud_sync_password,
            cloud_sync::save_cloud_sync_snapshot,
            cloud_sync::read_cloud_sync_snapshot,
            credentials::list_credentials,
            credentials::get_credentials_storage,
            credentials::set_credentials_storage,
            credentials::save_credential,
            credentials::delete_credential,
            credentials::read_private_key_file,
            credentials::read_public_key_file,
            known_hosts::list_known_hosts,
            known_hosts::delete_known_host,
            connection_logs::list_connection_logs,
            health_scan::start_health_scan,
            health_scan::list_health_scan_history,
            health_scan::cancel_health_scan,
            health_scan::answer_health_scan_auth,
            vault::vault_push,
            vault::vault_pull,
            vault::vault_migrate_path,
            terminal::start_session,
            terminal::pick_terminal_directory,
            terminal::local_session_directory,
            terminal::write_session,
            terminal::touch_session_activity,
            terminal::resize_session,
            terminal::close_session,
            terminal::ack_session,
            terminal::answer_session_auth,
            session_windows::prepare_session_transfer,
            session_windows::open_session_window,
            session_windows::return_session_window,
            session_windows::claim_session_window,
            session_windows::commit_session_window,
            session_windows::cancel_session_transfer,
            session_windows::update_session_window_access,
            session_windows::main_window_ready,
            session_windows::present_main_window,
            session_windows::open_local_terminal_window,
            serial::list_serial_ports,
            serial::start_serial_session,
            serial::write_serial_session,
            serial::ack_serial_session,
            serial::close_serial_session,
            telnet::start_telnet_session,
            telnet::write_telnet_session,
            telnet::resize_telnet_session,
            telnet::ack_telnet_session,
            telnet::close_telnet_session,
            vnc::start_vnc_session,
            vnc::write_vnc_session,
            vnc::ack_vnc_session,
            vnc::close_vnc_session,
            vnc::write_vnc_transfer_frame,
            vnc::read_vnc_transfer_frame,
            external_links::open_terminal_link,
            files::list_local_files,
            files::reveal_local_entry,
            files::connect_files,
            files::file_connection_alive,
            files::list_remote_files,
            files::create_file_directory,
            files::delete_file_entry,
            files::disconnect_files,
            files::answer_file_auth,
            files::transfer_files,
            files::cancel_file_transfer,
            ssh_config::import_ssh_config,
            read_ssh_config,
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && matches!(
                    event,
                    tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
                )
            {
                if let Err(error) = mobile_transfer::invalidate_context() {
                    eprintln!("Termfaro device transfer cleanup: {error}");
                }
            }
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if let Err(error) = window
                    .app_handle()
                    .state::<session_windows::SessionWindows>()
                    .destroyed(window.app_handle(), window.label())
                {
                    eprintln!("Termfaro session window cleanup: {error}");
                }
                #[cfg(target_os = "macos")]
                if window.label() == "main" && QUIT_AFTER_MAIN_CLOSE.swap(false, Ordering::Relaxed)
                {
                    window.app_handle().exit(0);
                }
            }
        });

    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(|app| {
            use tauri::menu::{
                Menu, MenuItem, PredefinedMenuItem, Submenu, HELP_SUBMENU_ID, WINDOW_SUBMENU_ID,
            };

            // Default File and Window menus both bind Cmd+W to native window closing.
            let close_tab =
                MenuItem::with_id(app, "close-active-tab", "关闭标签", true, Some("Cmd+W"))?;
            let settings = MenuItem::with_id(app, "open-settings", "设置…", true, Some("Cmd+,"))?;
            let quit = MenuItem::with_id(app, "quit-app", "退出 Termfaro", true, Some("Cmd+Q"))?;
            Menu::with_items(
                app,
                &[
                    &Submenu::with_items(
                        app,
                        "Termfaro",
                        true,
                        &[
                            &PredefinedMenuItem::about(app, None, None)?,
                            &settings,
                            &PredefinedMenuItem::separator(app)?,
                            &PredefinedMenuItem::services(app, None)?,
                            &PredefinedMenuItem::separator(app)?,
                            &PredefinedMenuItem::hide(app, None)?,
                            &PredefinedMenuItem::hide_others(app, None)?,
                            &PredefinedMenuItem::separator(app)?,
                            &quit,
                        ],
                    )?,
                    &Submenu::with_items(app, "File", true, &[&close_tab])?,
                    &Submenu::with_items(
                        app,
                        "Edit",
                        true,
                        &[
                            &PredefinedMenuItem::undo(app, None)?,
                            &PredefinedMenuItem::redo(app, None)?,
                            &PredefinedMenuItem::separator(app)?,
                            &PredefinedMenuItem::cut(app, None)?,
                            &PredefinedMenuItem::copy(app, None)?,
                            &PredefinedMenuItem::paste(app, None)?,
                            &PredefinedMenuItem::select_all(app, None)?,
                        ],
                    )?,
                    &Submenu::with_items(
                        app,
                        "View",
                        true,
                        &[&PredefinedMenuItem::fullscreen(app, None)?],
                    )?,
                    &Submenu::with_id_and_items(
                        app,
                        WINDOW_SUBMENU_ID,
                        "Window",
                        true,
                        &[
                            &PredefinedMenuItem::minimize(app, None)?,
                            &PredefinedMenuItem::maximize(app, None)?,
                        ],
                    )?,
                    &Submenu::with_id_and_items(app, HELP_SUBMENU_ID, "Help", true, &[])?,
                ],
            )
        })
        .on_menu_event(|app, event| {
            if event.id() == "quit-app" {
                if let Some(main) = app.get_webview_window("main") {
                    // The main WebView flushes its session tabs before closing.
                    QUIT_AFTER_MAIN_CLOSE.store(true, Ordering::Relaxed);
                    if let Err(error) = main.close() {
                        QUIT_AFTER_MAIN_CLOSE.store(false, Ordering::Relaxed);
                        eprintln!("Termfaro quit: {error}");
                    }
                } else {
                    app.exit(0);
                }
                return;
            }
            let mut focused = None;
            for window in app.webview_windows().into_values() {
                match window.is_focused() {
                    Ok(true) => {
                        focused = Some(window);
                        break;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("Termfaro focused window: {error}");
                        return;
                    }
                }
            }
            if event.id() == "close-active-tab" {
                let Some(window) = focused else {
                    return;
                };
                if let Err(error) = app.emit_to(
                    tauri::EventTarget::webview_window(window.label()),
                    "close-active-tab",
                    (),
                ) {
                    eprintln!("Termfaro close active tab: {error}");
                }
            } else if event.id() == "open-settings" {
                if let Err(error) = session_windows::show_main_window(app, true) {
                    eprintln!("Termfaro open settings: {error}");
                }
            }
        });

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            report_startup_error(&error.to_string());
            std::process::exit(1);
        }
    };
    match profiles::initialize(app.handle()) {
        Ok(true) => {
            workspace_open::enqueue(
                app.handle(),
                workspace_open::argument_paths(
                    std::env::args_os().map(PathBuf::from),
                    std::env::current_dir().ok().as_deref(),
                ),
            );
        }
        Ok(false) => {}
        Err(error) => {
            report_startup_error(&error);
            std::process::exit(1);
        }
    }
    app.run(|app, event| {
        #[cfg(target_os = "macos")]
        if matches!(event, tauri::RunEvent::Reopen { .. })
            || match &event {
                tauri::RunEvent::Opened { urls } => workspace_open::enqueue(
                    app,
                    urls.iter().filter_map(|url| url.to_file_path().ok()),
                ),
                _ => false,
            }
        {
            if let Err(error) = session_windows::show_main_window(app, false) {
                eprintln!("Termfaro reopen main window: {error}");
            }
        }
        if let tauri::RunEvent::Exit = event {
            if let Err(error) = dock_menu::cleanup() {
                eprintln!("Termfaro Dock menu cleanup: {error}");
            }
            if let Err(error) = mouse_highlight::cleanup() {
                eprintln!("Termfaro mouse highlight cleanup: {error}");
            }
            if let Err(error) = mobile_transfer::invalidate_context() {
                eprintln!("Termfaro device transfer cleanup: {error}");
            }
            if let Err(error) = app.state::<health_scan::HealthScans>().close_all() {
                eprintln!("Termfaro health scan cleanup: {error}");
            }
            if let Err(error) = app.state::<serial::SerialSessions>().close_all() {
                eprintln!("Termfaro serial connection cleanup: {error}");
            }
            if let Err(error) = app.state::<telnet::TelnetSessions>().close_all() {
                eprintln!("Termfaro Telnet connection cleanup: {error}");
            }
            if let Err(error) = app.state::<vnc::VncSessions>().close_all() {
                eprintln!("Termfaro VNC connection cleanup: {error}");
            }
            if let Err(error) = app.state::<terminal::Sessions>().close_all() {
                eprintln!("Termfaro session cleanup: {error}");
            }
            if let Err(error) =
                tauri::async_runtime::block_on(app.state::<files::Files>().close_all())
            {
                eprintln!("Termfaro file connection cleanup: {error}");
            }
        }
    });
}

#[cfg(test)]
mod bundle_identity_tests {
    use tauri::{
        test::{mock_builder, mock_context, noop_assets},
        Manager,
    };

    #[test]
    fn package_identifier_and_default_namespace_use_termfaro_with_restricted_font_scope() {
        let mut config: tauri::utils::config::Config =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config.identifier, "termfaro.kodify.vip");
        config.app.windows.clear();
        let mut context = mock_context(noop_assets());
        *context.config_mut() = config;
        let app = mock_builder().build(context).unwrap();
        let paths = app.path();
        assert_eq!(
            paths.app_data_dir().unwrap(),
            paths.data_dir().unwrap().join("termfaro.kodify.vip")
        );
        assert_eq!(
            paths.app_local_data_dir().unwrap(),
            paths.local_data_dir().unwrap().join("termfaro.kodify.vip")
        );
        let probe = uuid::Uuid::new_v4().to_string();
        let local = paths.app_local_data_dir().unwrap();
        let scope = app.asset_protocol_scope();
        assert!(scope.is_allowed(local.join("font-assets").join(format!("{probe}.ttf"))));
        assert!(scope.is_allowed(local.join("font-assets").join(format!("{probe}.otf"))));
        assert!(!scope.is_allowed(local.join("font-assets").join(format!("{probe}.enc"))));
        assert!(!scope.is_allowed(local.join("font-assets").join(format!("{probe}.tto"))));
        for name in crate::storage_files::ALL {
            assert!(!scope.is_allowed(local.join(name)));
        }
        assert!(!scope.is_allowed(local.join(format!("{probe}.ttf"))));
    }
}
