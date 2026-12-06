#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod agents;
mod claude_theme_choice;
mod claude_trust;
mod claude_themes;
mod clipimg;
mod commands;
mod conpty_bundle;
mod consumo;
mod fonts;
mod git;
mod glass;
mod history;
mod hostkey;
mod idle;
mod mcp;
mod mcp_exec;
mod mcp_manager;
mod metrics;
mod net;
mod portfwd;
mod providers;
mod pty;
mod quota;
mod remote_metrics;
mod second_opinion;
mod sftp;
mod shells;
mod sshcfg;
mod store;
mod subtranscript;
mod tokens;
mod updater;
mod usage_query;
mod usage_renew;
mod vault;

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};

pub struct Prefs {
    pub close_to_tray: AtomicBool,
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Textos por defecto (inglés) del menú de la bandeja; el frontend los cambia con `set_tray_labels`.
const TRAY_SHOW: &str = "Show Orchestra";
const TRAY_QUIT: &str = "Quit (closes all terminals)";

fn tray_menu(app: &AppHandle, show: &str, quit: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let show = MenuItem::with_id(app, "show", show, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    Menu::with_items(app, &[&show, &quit])
}

/// Cambia los textos del menú de la bandeja (idioma de la interfaz). Los ids de los items no cambian.
#[tauri::command]
fn set_tray_labels(app: AppHandle, show: String, quit: String) -> Result<(), String> {
    let menu = tray_menu(&app, &show, &quit).map_err(|e| e.to_string())?;
    if let Some(tray) = app.tray_by_id("main") {
        tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() {
    // ssh invoca este exe como SSH_ASKPASS: imprime el secreto y sale, sin abrir ventana.
    {
        let args: Vec<String> = std::env::args().collect();
        if vault::is_askpass_invocation(&args) {
            std::process::exit(vault::run_askpass(&args));
        }
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(std::sync::Arc::new(sftp::Manager::default()))
        .manage(updater::Pending::default())
        .manage(pty::PtyManager::default())
        .manage(Prefs {
            close_to_tray: AtomicBool::new(true),
        })
        .invoke_handler(tauri::generate_handler![
            commands::pty_spawn,
            commands::pty_attach,
            commands::pty_write,
            commands::pty_resize,
            commands::pty_kill,
            commands::pty_close,
            commands::pty_list,
            commands::detect_shells,
            commands::list_fonts,
            commands::claude_themes_write,
            commands::claude_theme_set,
            commands::ssh_config_hosts,
            commands::home_dir,
            commands::open_url,
            net::net_ping,
            git::git_info,
            git::git_available,
            commands::set_close_to_tray,
            glass::set_window_glass,
            set_tray_labels,
            vault::secret_set,
            vault::secret_exists,
            vault::secret_delete,
            vault::secret_copy,
            vault::ssh_keys_list,
            vault::ssh_keygen,
            vault::ssh_key_reveal,
            vault::ssh_key_forget_passphrase,
            hostkey::hostkey_probe,
            hostkey::hostkey_trust,
            agents::agent_scan,
            agents::claude_session_exists,
            consumo::consumo_session,
            consumo::consumo_scan,
            consumo::consumo_cancel,
            consumo::consumo_pane,
            consumo::consumo_report,
            consumo::consumo_save_report,
            subtranscript::agent_transcript,
            idle::system_idle_seconds,
            idle::dev_autocompact_override,
            idle::dev_autocompact_log,
            accounts::claude_profiles,
            accounts::prepare_claude_dir,
            providers::provider_detect,
            providers::provider_prepare,
            providers::provider_status,
            quota::quota_prepare,
            claude_trust::claude_trust_folder,
            quota::quota_read,
            usage_query::usage_fetch,
            store::load_state,
            store::save_state,
            store::data_dir,
            store::open_data_dir,
            store::open_account_dir,
            mcp::mcp_configure,
            mcp::mcp_info,
            mcp::mcp_token,
            mcp::mcp_regenerate_token,
            mcp::mcp_sync,
            mcp::mcp_audit,
            mcp::mcp_approval_answer,
            mcp_manager::mcpm_list,
            mcp_manager::mcpm_probe,
            mcp_manager::mcpm_stamp,
            mcp_manager::write::mcpm_plan,
            mcp_manager::write::mcpm_apply,
            mcp_manager::write::mcpm_undo_info,
            mcp_manager::write::mcpm_undo,
            mcp_manager::write::mcpm_reveal,
            second_opinion::so_status,
            second_opinion::so_register,
            second_opinion::so_config_get,
            second_opinion::so_config_set,
            second_opinion::so_agy_usage,
            second_opinion::so_agy_models,
            second_opinion::so_check_dir,
            second_opinion::so_reveal,
            metrics::metrics_sample,
            metrics::metrics_reset,
            metrics::metrics_history,
            remote_metrics::rmetrics_start,
            remote_metrics::rmetrics_stop,
            remote_metrics::rmetrics_sample,
            remote_metrics::rmetrics_hidden,
            remote_metrics::rmetrics_history,
            portfwd::pfwd_start,
            portfwd::pfwd_stop,
            portfwd::pfwd_list,
            sftp::sftp_list,
            sftp::sftp_stat,
            sftp::sftp_mkdir,
            sftp::sftp_rename,
            sftp::sftp_remove,
            sftp::sftp_upload,
            sftp::sftp_download,
            sftp::sftp_cancel,
            sftp::sftp_downloads_dir,
            sftp::sftp_pick,
            sftp::sftp_reveal,
            clipimg::clipboard_image_info,
            clipimg::clipboard_image_to_file,
            clipimg::clipboard_write_text,
            clipimg::ssh_upload_image,
            updater::update_env,
            updater::update_check,
            updater::update_install,
        ])
        .setup(|app| {
            // ConPTY propio en Windows 10 (ratón en las apps de terminal): antes de abrir ningún PTY.
            if let Ok(dir) = store::base_dir(app.handle()) {
                conpty_bundle::init(&dir);
            }
            app.manage(mcp::McpManager::new(app.handle()));
            let rm = remote_metrics::Manager::new(std::sync::Arc::new(remote_metrics::SshLauncher), Default::default());
            remote_metrics::spawn_reaper(&rm);
            app.manage(rm);
            app.manage(portfwd::Manager::new(std::sync::Arc::new(portfwd::SshSpawner), Default::default()));
            fonts::snapshot_at_start();
            clipimg::cleanup_on_start(app.handle());
            clipimg::install_drop_bridge(app.handle());
            let menu = tray_menu(app.handle(), TRAY_SHOW, TRAY_QUIT)?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("Orchestra")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_main(app),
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
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Cerrar con la X no mata las sesiones: la ventana se oculta a la bandeja.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let prefs = window.state::<Prefs>();
                let ptys = window.state::<pty::PtyManager>();
                if prefs.close_to_tray.load(Ordering::Relaxed) && ptys.has_live() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error building Orchestra")
        .run(|app, event| {
            // Al salir, el servidor MCP se para y claude-mcp.json deja de apuntar a un puerto muerto.
            if let tauri::RunEvent::Exit = event {
                if let Some(m) = app.try_state::<mcp::McpManager>() {
                    m.shutdown();
                }
                if let Some(m) = app.try_state::<std::sync::Arc<remote_metrics::Manager>>() {
                    m.shutdown();
                }
                if let Some(m) = app.try_state::<std::sync::Arc<sftp::Manager>>() {
                    m.shutdown();
                }
                // Túneles SSH: se matan todos sus ssh (ninguno queda huérfano).
                if let Some(m) = app.try_state::<std::sync::Arc<portfwd::Manager>>() {
                    m.shutdown();
                }
            }
        });
}
