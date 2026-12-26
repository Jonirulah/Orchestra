#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod backup_file; // backups written to a fixed file (Settings → Data → Export now)
mod agent_hook; // agents-x: hooks of agents that are not Claude Code (--agent-hook <kind> <event> <dir>)
mod agent_kinds; // kinds: one descriptor per agent kind (src/lib/agentkinds.json)
mod agents;
mod agy_pane; // kinds: what an Antigravity pane says about itself (conversation, model, context)
mod claude_theme_choice;
mod claude_trust;
mod claude_themes;
mod clipimg;
mod commands;
mod compositor_reset; // WebView2's compositor slows down over the hours: reset every few minutes
mod conpty_bundle;
mod consumption;
mod conversations; // the saved Claude conversations of a folder, here or on a host (conversation picker)
mod encbackup; // encrypted full backup: the plain one plus Orchestra's vault secrets
mod fonts;
mod geoip; // country flag + ASN of SSH hosts, from the embedded DB-IP Lite databases (local only)
mod git;
mod glass;
mod guard;
mod guard_hook;
mod history;
mod history_search;
mod hooks_agy; // agy-x: Antigravity adapter + its opt-in plugin
mod hostkey;
mod hooks_codex; // codex-x: Codex CLI adapter (hooks registered per launch with -c)
mod idle;
mod lifecycle; // the one close path (window X, tray Quit) and the one backend shutdown (exit and the updater)
mod instance; // which Orchestra this is: the normal one or a separate (QA) instance with its own data, vault and profile
mod machine;
mod mcp;
mod mcp_exec;
mod mcp_manager;
mod metrics;
mod net;
mod notify_tap; // a click on a notification brings the window up and focuses its pane
mod portfwd;
mod providers;
mod pty;
mod quota;
mod receipt;
mod remote_agents; // Codex and opencode on an SSH host (plan F6.2)
mod remote_claude;
mod remote_launch; // Claude Code on an SSH host with an account token (opt-in; docs/SECURITY.md)
mod remote_metrics;
mod second_opinion;
mod sftp;
mod si_mode;
mod si_protect;
mod si_tree;
mod shells;
mod single; // one Orchestra per data folder: a second launch shows the running one
mod so_live;
mod sshcfg;
mod sshroute; // how ssh would reach a host (ssh -G, guarded by a scan of the config files), for the country flags
mod sshprompt; // in-app answers for the login prompts of user-started background ssh calls (F6.4)
mod store;
mod subtranscript;
mod titlebar; // the main window has no Windows caption unless the user asked for it (Settings → General)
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
    /// Remote Claude panes (account token sent to an SSH host) allowed. Off until the frontend's setting says otherwise.
    pub remote_claude: AtomicBool,
}

pub(crate) fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Default (English) labels of the tray menu; the frontend changes them with `set_tray_labels`.
const TRAY_SHOW: &str = "Show Orchestra";
const TRAY_QUIT: &str = "Quit (closes all terminals)";

fn tray_menu(app: &AppHandle, show: &str, quit: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let show = MenuItem::with_id(app, "show", show, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    Menu::with_items(app, &[&show, &quit])
}

/// Changes the tray menu labels (UI language). Item ids do not change.
#[tauri::command]
fn set_tray_labels(app: AppHandle, show: String, quit: String) -> Result<(), String> {
    let menu = tray_menu(&app, &show, &quit).map_err(|e| e.to_string())?;
    if let Some(tray) = app.tray_by_id("main") {
        tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Release builds: WebView2's browser keys off (F5 / Ctrl+R reload, Ctrl+P print, Ctrl+F find, zoom, F12). A reload would drop
/// every terminal view at once. Editing and clipboard keys stay. The page also blocks the reload keys and the native menu
/// (src/lib/reloadguard.ts); dev builds keep the browser keys for the dev tools.
fn no_browser_keys(app: &AppHandle) {
    #[cfg(all(windows, not(debug_assertions)))]
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.with_webview(|wv| unsafe {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
            use windows_core::Interface;
            if let Ok(core) = wv.controller().CoreWebView2() {
                if let Ok(s) = core.Settings().and_then(|s| s.cast::<ICoreWebView2Settings3>()) {
                    let _ = s.SetAreBrowserAcceleratorKeysEnabled(false);
                }
            }
        });
    }
    #[cfg(not(all(windows, not(debug_assertions))))]
    let _ = app;
}

fn main() {
    // ssh runs this exe as SSH_ASKPASS: it prints the secret and exits, without opening a window.
    {
        // Lossy: a prompt with text Windows can't turn into a String (server text) must not panic here.
        let args: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
        if vault::is_askpass_invocation(&args) {
            std::process::exit(vault::run_askpass(&args));
        }
        // Claude Code runs this exe as a hook (guard rules, subagent receipts): it answers on stdout and exits.
        if guard_hook::is_hook_invocation(&args) {
            std::process::exit(guard_hook::run(&args));
        }
        // Claude Code runs this exe as the Super Intelligence hook: it reads stdin, prints its decision and exits.
        if si_mode::is_hook_invocation(&args) {
            std::process::exit(si_mode::run_hook(&args));
        }
        // agents-x: Codex and Antigravity run this exe as their hook, through an adapter per agent kind.
        if agent_hook::is_hook_invocation(&args) { std::process::exit(agent_hook::run(&args)); }
    }
    // Which Orchestra this is (instance.rs). A wrong ORCHESTRA_INSTANCE refuses to start: never the real profile by mistake.
    let inst = match instance::init() {
        Ok(i) => i,
        Err(e) => {
            single::message(&match e {
                instance::Invalid::Name(n) => format!(
                    "ORCHESTRA_INSTANCE is not a valid instance name: \"{n}\".

Use 1-32 letters, digits or hyphens (\"default\" is the normal Orchestra)." // i18n-ignore: before the UI exists
                ),
                instance::Invalid::Marker => "The data folder's instance-name file cannot be read or is damaged. Restore it (it holds this instance's name; its saved secrets are under that name) and start Orchestra again.".into(), // i18n-ignore: before the UI exists
                instance::Invalid::Unwritable => "Orchestra cannot write to its data folder (ORCHESTRA_DATA_DIR). Check the folder and its permissions.".into(), // i18n-ignore: before the UI exists
            });
            std::process::exit(2);
        }
    };
    // A separate instance gets its own WebView2 profile, inside its data folder (the normal one keeps Tauri's default).
    // Through the environment, before the webview exists; pty.rs keeps it out of the panes.
    if let Some(dir) = instance::default_data_dir().and_then(|d| inst.webview_dir(&d)) {
        if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
            std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir);
        }
    }
    // One Orchestra per data folder (single.rs): a second launch brings the running one to the front and exits. The wait
    // covers a copy that is still closing (an update relaunch). A folder that cannot be held alone is never written: the
    // start is refused (Retry / Cancel) instead of running without the check.
    let Some(data_dir) = instance::data_dir() else {
        single::message("Orchestra cannot find its data folder (the Windows AppData folder is not available), so it cannot start. Set ORCHESTRA_DATA_DIR to a folder you can write, or check your Windows profile."); // i18n-ignore: before the UI exists
        std::process::exit(2);
    };
    let _single = loop {
        match single::start(&data_dir, single::WAIT_HELD, single::WAIT_UNAVAILABLE) {
            single::Start::First(g) => break g,
            single::Start::Shown => std::process::exit(0),
            single::Start::Busy => {
                if !single::ask_retry(&format!("Another program holds the lock of Orchestra's data folder and no Orchestra answers.\n\nFolder: {}\n\nUsually it is Orchestra itself, still running or closing: quit it (Quit in the tray icon, or Task Manager) and choose Retry. An antivirus, backup or sync tool scanning the folder can also hold it for a moment.", data_dir.display())) { // i18n-ignore: before the UI exists
                    std::process::exit(0);
                }
            }
            single::Start::Refused(why) => {
                if !single::ask_retry(&format!("Orchestra cannot lock its data folder, so it cannot make sure no other Orchestra is using it. It has not started and has not changed anything.\n\nFolder: {}\nReason: {why}\n\nCheck that the folder exists and that you can write to it, that instance.lock in it is a normal file (not a folder), and that no antivirus, backup or sync tool is blocking it. Then choose Retry.", data_dir.display())) { // i18n-ignore: before the UI exists
                    std::process::exit(1);
                }
            }
        }
    };
    // Held until the shutdown releases it (lifecycle.rs), or until the process ends.
    single::hold(_single, data_dir.clone());
    let single_dir = Some(data_dir.clone());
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
            remote_claude: AtomicBool::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            commands::pty_spawn,
            commands::pty_attach,
            commands::pty_write,
            commands::pty_resize,
            commands::pty_kill,
            commands::pty_close,
            commands::pty_hello,
            commands::pty_list,
            commands::detect_shells,
            commands::list_fonts,
            commands::claude_themes_write,
            commands::claude_theme_set,
            commands::ssh_config_hosts,
            commands::home_dir,
            commands::dir_exists,
            commands::open_url,
            net::net_ping,
            geoip::geo_lookup,
            geoip::geo_status,
            geoip::geo_config_stamp,
            git::git_info,
            git::git_available,
            commands::set_close_to_tray,
            commands::set_remote_claude,
            commands::remote_claude_end,
            glass::set_window_glass,
            set_tray_labels,
            vault::secret_set,
            vault::secret_exists,
            vault::secret_delete,
            vault::secret_copy,
            vault::ssh_keys_list,
            encbackup::backup_encrypt,
            encbackup::backup_peek,
            backup_file::backup_pick_path,
            backup_file::backup_targets,
            backup_file::backup_forget_path,
            backup_file::backup_write_plain,
            encbackup::backup_decrypt,
            encbackup::backup_apply_secrets,
            encbackup::backup_discard_secrets,
            vault::ssh_keygen,
            vault::ssh_key_reveal,
            vault::ssh_key_forget_passphrase,
            hostkey::hostkey_probe,
            hostkey::hostkey_trust,
            agents::agent_scan,
            agents::claude_session_exists,
            agy_pane::agy_conversation_exists, // kinds
            consumption::consumption_session,
            consumption::consumption_scan,
            consumption::consumption_cancel,
            consumption::consumption_pane,
            consumption::consumption_report,
            consumption::consumption_save_report,
            subtranscript::agent_transcript,
            receipt::agent_receipt,
            guard::guard_state,
            guard::guard_set_config,
            guard::guard_set_rule,
            guard::guard_add_project,
            guard::guard_open_dir,
            guard::guard_settings_path,
            so_live::so_live_list,
            so_live::so_live_read,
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
            usage_query::usage_consent,
            store::load_state,
            store::save_state,
            store::state_safety_copy,
            store::state_generations,
            store::state_quarantine,
            store::state_restore_generation,
            store::boot_quit,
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
            second_opinion::so_doctor,
            // codex-x: Codex hooks (registered per launch; experimental, not verified live)
            hooks_codex::codex_hooks_info,
            hooks_codex::codex_hooks_doctor,
            si_mode::si_prepare,
            si_mode::si_remove,
            si_mode::si_sync,
            si_mode::si_quota,
            // agy-x: Antigravity hooks (opt-in plugin per account)
            hooks_agy::agy_hooks_info,
            hooks_agy::agy_hooks_status,
            hooks_agy::agy_hooks_install,
            hooks_agy::agy_hooks_remove,
            metrics::metrics_sample,
            metrics::metrics_reset,
            metrics::metrics_history,
            machine::machine_panes,
            remote_claude::remote_claude_settings_read,
            remote_claude::remote_claude_settings_write,
            remote_claude::remote_agent_card,
            remote_claude::remote_tmux_sessions,
            remote_claude::remote_claude_logout,
            remote_agents::remote_agent_sessions,
            remote_claude::remote_tmux_capture,
            conversations::claude_conversations,
            conversations::remote_conversations,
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
            sftp::text::sftp_read_text,
            sftp::text::sftp_write_text,
            sftp::sftp_upload,
            sftp::sftp_download,
            sftp::sftp_cancel,
            sftp::sftp_downloads_dir,
            sftp::sftp_pick,
            sftp::sftp_reveal,
            sftp::dropup::ssh_drop_upload,
            sftp::dropup::ssh_drop_cleanup,
            clipimg::clipboard_image_info,
            clipimg::clipboard_image_to_file,
            clipimg::clipboard_write_text,
            clipimg::ssh_upload_image,
            sshprompt::ssh_prompt_answer,
            sshprompt::ssh_login_retry,
            updater::update_env,
            updater::update_check,
            updater::update_download,
            updater::update_apply,
            updater::update_cancel,
            history_search::history_status,
            history_search::history_search,
            history_search::history_read,
            instance::instance_info,
            titlebar::set_system_title_bar,
            lifecycle::exit_listening,
            lifecycle::exit_ack,
            compositor_reset::compositor_reset,
            lifecycle::app_quit,
            lifecycle::app_show,
        ])
        .setup(move |app| {
            // The window is created hidden: its title bar is set as saved before it first appears (titlebar.rs).
            titlebar::apply_saved_and_show(app.handle());
            // Our own ConPTY on Windows 10 (mouse in terminal apps): before opening any PTY.
            if let Ok(dir) = store::base_dir(app.handle()) {
                guard::set_data_dir(dir.clone());
                conpty_bundle::init(&dir);
                history_search::start(dir);
            }
            machine::init(app.handle());
            notify_tap::install(app.handle());
            app.manage(mcp::McpManager::new(app.handle()));
            sshprompt::init(app.handle());
            let rm = remote_metrics::Manager::new(std::sync::Arc::new(remote_metrics::SshLauncher), Default::default());
            remote_metrics::spawn_reaper(&rm);
            app.manage(rm);
            app.manage(portfwd::Manager::new(std::sync::Arc::new(portfwd::SshSpawner), Default::default()));
            fonts::snapshot_at_start();
            clipimg::cleanup_on_start(app.handle());
            clipimg::install_drop_bridge(app.handle());
            no_browser_keys(app.handle());
            compositor_reset::start(app.handle());
            // The running copy answers a second launch (single.rs) by showing its window, also from the tray.
            if let Some(dir) = &single_dir {
                let h = app.handle().clone();
                let _ = single::listen(dir, move || {
                    let h2 = h.clone();
                    let _ = h.run_on_main_thread(move || show_main(&h2));
                });
            }
            // A separate instance says so in the title bar and the tray, so it is never mistaken for the real one.
            let tooltip = match &instance::current().name {
                Some(n) => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.set_title(&format!("Orchestra · {n}"));
                    }
                    format!("Orchestra · {n}")
                }
                None => "Orchestra".to_string(),
            };
            let menu = tray_menu(app.handle(), TRAY_SHOW, TRAY_QUIT)?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip(&tooltip)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_main(app),
                    // Through the page: unsaved editors and the final state write first (lifecycle.rs).
                    "quit" => lifecycle::request_exit(app, "tray"),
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
            // The window's close (X, Alt+F4, taskbar, `getCurrentWindow().close()`): the one close path (lifecycle.rs).
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Always prevented: the window is only ever destroyed by the exit itself, after the shutdown (lifecycle.rs).
                api.prevent_close();
                if lifecycle::quitting() {
                    return; // a quit is under way
                }
                let prefs = window.state::<Prefs>();
                let ptys = window.state::<pty::PtyManager>();
                if prefs.close_to_tray.load(Ordering::Relaxed) && ptys.has_live() {
                    // Closing does not kill the sessions: the window hides to the tray (the page and its editors stay).
                    let _ = window.hide();
                } else {
                    let app = window.app_handle().clone();
                    lifecycle::request_exit(&app, "window");
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error building Orchestra")
        .run(|app, event| {
            // Every exit (Quit, the window's close, boot_quit, any app.exit) ends in the one backend shutdown (lifecycle.rs):
            // the instance is marked as exiting, the state settles, SSH services and terminals stop, the lock is released.
            if let tauri::RunEvent::Exit = event {
                lifecycle::shutdown(app);
            }
        });
}
