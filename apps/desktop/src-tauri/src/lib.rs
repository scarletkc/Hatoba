//! The WebView never receives secrets (spec §3.2).

mod app_menu;
mod app_proxy;
mod cli_access;
mod commands;
mod conflict_view;
mod connection;
mod convert;
mod dashboard;
mod deploy;
mod device;
mod dto;
mod host_chain;
mod import;
mod launch;
mod local;
mod lock;
mod logging;
mod notification;
mod platform;
mod prefs;
mod quit;
mod remote_edit;
mod sign_in_page;
mod ssh;
mod ssh_agent;
mod state;
mod sync;
mod telemetry;
mod terminal;
mod tray;
mod update;

use commands::{
    ai as ai_cmd, allowances, app, cli, dashboard as dashboard_cmd, deploy as deploy_cmd, forwards,
    history, hosts, import as import_cmd, keys, local as local_cmd, mcp as mcp_cmd,
    memory as memory_cmd, proxies, quick, serial as serial_cmd, settings, sftp, skills, snippets,
    ssh as ssh_cmd, sync as sync_cmd, telemetry as telemetry_cmd, telnet as telnet_cmd,
    terminal as terminal_cmd, vault,
};
// `crate::error`: `AppError`, which every command returns, is in a crate the assistant's shares.
use hatoba_ipc::error;
use tauri::Manager;
use tauri_specta::{collect_commands, collect_events};

/// The build's Tauri configuration, which `build.rs` reads, names the endpoint and the executable.
pub const CLI_APP: hatoba_cli::App = hatoba_cli::App {
    identifier: env!("HATOBA_IDENTIFIER"),
    main_binary: env!("HATOBA_MAIN_BINARY"),
    version: env!("CARGO_PKG_VERSION"),
};

pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .error_handling(tauri_specta::ErrorHandlingMode::Throw)
        // i64 timestamps (Unix ms) and u64 sizes stay far below 2^53.
        .dangerously_cast_bigints_to_number()
        .commands(collect_commands![
            app::app_info,
            app::window_snap_overlay,
            app::window_zoom,
            app::window_floating,
            app::window_hide_to_tray,
            app::app_quit,
            app::app_quit_confirmed,
            app::app_menu_set,
            app::tray_set_menu,
            app::notification_show,
            app::save_text_file,
            app::activity_ping,
            app::update_check,
            app::update_download,
            app::update_install,
            app::update_take_upgrade,
            app::update_take_failed,
            cli::launch_take,
            cli::cli_command_get,
            cli::cli_command_set,
            cli::cli_access_set,
            cli::cli_activity_list,
            vault::vault_status,
            vault::vault_create,
            vault::vault_unlock,
            vault::vault_unlock_biometric,
            vault::vault_unlock_pin,
            vault::vault_lock,
            vault::vault_verify_password,
            vault::vault_change_password,
            vault::vault_recover,
            vault::vault_restore_from_cloud,
            vault::vault_export_backup,
            vault::vault_rotate_recovery,
            vault::biometric_enable,
            vault::biometric_disable,
            vault::pin_enable,
            vault::pin_disable,
            vault::pin_set_persist,
            hosts::workspace_snapshot,
            hosts::hosts_list,
            hosts::host_get,
            hosts::host_save,
            hosts::host_delete,
            hosts::host_duplicate,
            hosts::hosts_arrange,
            hosts::hosts_set_favorite,
            hosts::hosts_delete,
            hosts::host_set_show_stats,
            hosts::dashboard_set_shown,
            hosts::host_copy_password,
            hosts::host_show_password,
            hosts::groups_list,
            hosts::group_save,
            hosts::group_delete,
            hosts::tags_list,
            hosts::hosts_probe,
            dashboard_cmd::dashboard_watch,
            dashboard_cmd::dashboard_unwatch,
            dashboard_cmd::dashboard_retry,
            import_cmd::hosts_import_preview,
            import_cmd::hosts_import,
            proxies::proxies_list,
            proxies::proxy_save,
            proxies::proxy_delete,
            proxies::proxy_show_password,
            keys::keys_list,
            keys::key_import,
            keys::key_generate,
            keys::key_rename,
            keys::key_delete,
            keys::key_public,
            keys::key_deploy,
            keys::known_hosts_list,
            keys::known_host_delete,
            keys::known_hosts_import_preview,
            keys::known_hosts_import,
            ssh_cmd::ssh_connect,
            ssh_cmd::ssh_connect_target,
            quick::recent_targets_list,
            quick::recent_target_remove,
            ssh_cmd::ssh_write,
            ssh_cmd::ssh_write_bytes,
            ssh_cmd::ssh_resize,
            ssh_cmd::ssh_disconnect,
            ssh_cmd::ssh_stats_start,
            ssh_cmd::ssh_stats_stop,
            ssh_cmd::ssh_suggestions,
            ssh_cmd::ssh_test,
            local_cmd::local_shells,
            local_cmd::local_open,
            local_cmd::local_write,
            local_cmd::local_write_bytes,
            local_cmd::local_resize,
            local_cmd::local_close,
            telnet_cmd::telnet_hosts_list,
            telnet_cmd::telnet_host_save,
            telnet_cmd::telnet_host_delete,
            telnet_cmd::telnet_host_duplicate,
            telnet_cmd::telnet_host_copy_password,
            telnet_cmd::telnet_open,
            telnet_cmd::telnet_open_target,
            telnet_cmd::telnet_write,
            telnet_cmd::telnet_write_bytes,
            telnet_cmd::telnet_resize,
            telnet_cmd::telnet_close,
            serial_cmd::serial_ports,
            serial_cmd::serial_hosts_list,
            serial_cmd::serial_host_save,
            serial_cmd::serial_host_set_port,
            serial_cmd::serial_host_delete,
            serial_cmd::serial_host_duplicate,
            serial_cmd::serial_open,
            serial_cmd::serial_write,
            serial_cmd::serial_write_bytes,
            serial_cmd::serial_send_break,
            serial_cmd::serial_close,
            terminal_cmd::terminal_ack,
            ssh_cmd::hostkey_respond,
            ssh_cmd::auth_prompt_respond,
            forwards::forwards_list_all,
            forwards::forward_save,
            forwards::forward_delete,
            forwards::forward_start,
            forwards::forward_stop,
            forwards::connections_list,
            snippets::snippet_save,
            snippets::snippet_delete,
            sftp::sftp_home,
            sftp::sftp_list,
            sftp::sftp_stat,
            sftp::sftp_download,
            sftp::sftp_download_into,
            sftp::sftp_upload,
            sftp::sftp_rename,
            sftp::sftp_remove,
            sftp::sftp_mkdir,
            sftp::transfer_cancel,
            sftp::sftp_edit_open,
            sftp::sftp_edit_reopen,
            sftp::sftp_edit_session,
            sftp::sftp_edit_upload,
            sftp::sftp_edit_discard,
            sftp::sftp_edit_stop,
            sftp::sftp_edit_changed,
            sftp::sftp_edit_list,
            sync_cmd::sync_status,
            sync_cmd::sync_test,
            sync_cmd::sync_configure,
            sync_cmd::sync_join,
            sync_cmd::sync_now,
            sync_cmd::sync_login,
            sync_cmd::sync_check_worker,
            sync_cmd::sync_dismiss_worker_update,
            sync_cmd::sync_set_auto,
            sync_cmd::sync_disconnect,
            sync_cmd::sync_devices,
            sync_cmd::sync_revoke_device,
            sync_cmd::sync_conflicts,
            sync_cmd::sync_conflict_resolve,
            deploy_cmd::deploy_start,
            deploy_cmd::deploy_sign_in,
            deploy_cmd::deploy_sign_in_again,
            deploy_cmd::deploy_sign_in_cancel,
            deploy_cmd::deploy_inspect,
            deploy_cmd::deploy_run,
            deploy_cmd::deploy_check,
            deploy_cmd::deploy_cleanup,
            deploy_cmd::deploy_cancel,
            deploy_cmd::deploy_setup,
            deploy_cmd::deploy_join,
            deploy_cmd::deploy_upgrade_defaults,
            deploy_cmd::deploy_upgrade_inspect,
            deploy_cmd::deploy_upgrade,
            settings::settings_get,
            settings::settings_save,
            settings::prefs_get,
            settings::prefs_save,
            settings::autostart_get,
            settings::autostart_set,
            settings::star_prompt_get,
            settings::star_prompt_done,
            telemetry_cmd::telemetry_used,
            telemetry_cmd::telemetry_ai_used,
            telemetry_cmd::telemetry_report,
            telemetry_cmd::telemetry_preview,
            history::command_history_list,
            history::command_history_add,
            history::command_history_remove,
            history::command_history_clear,
            ai_cmd::ai_providers_list,
            ai_cmd::ai_provider_save,
            ai_cmd::ai_provider_delete,
            ai_cmd::ai_provider_show_key,
            ai_cmd::ai_provider_models,
            ai_cmd::ai_provider_test,
            ai_cmd::ai_chatgpt_sign_in,
            ai_cmd::ai_chatgpt_sign_in_cancel,
            ai_cmd::ai_chatgpt_sign_out,
            ai_cmd::search_providers_list,
            ai_cmd::search_provider_save,
            ai_cmd::search_provider_delete,
            ai_cmd::search_provider_show_key,
            ai_cmd::search_provider_test,
            ai_cmd::ai_settings_get,
            ai_cmd::ai_settings_save,
            ai_cmd::ai_conversations_list,
            ai_cmd::ai_conversation_get,
            ai_cmd::ai_conversation_rename,
            ai_cmd::ai_conversation_pin,
            ai_cmd::ai_conversation_delete,
            ai_cmd::ai_conversation_fork,
            ai_cmd::ai_conversation_generate_title,
            ai_cmd::ai_send,
            ai_cmd::ai_retry,
            ai_cmd::ai_tool_result,
            ai_cmd::ai_tool_run,
            ai_cmd::ai_judge,
            ai_cmd::ai_judge_test,
            ai_cmd::ai_file_preview,
            ai_cmd::ai_file_changes,
            ai_cmd::ai_file_change_diff,
            ai_cmd::ai_file_revert,
            ai_cmd::ai_session_server,
            ai_cmd::ai_stop,
            ai_cmd::ai_compact,
            ai_cmd::ai_side_question,
            ai_cmd::ai_side_stop,
            ai_cmd::ai_suggest_message,
            ai_cmd::ai_suggest_stop,
            ai_cmd::ai_search,
            ai_cmd::ai_edit_resend,
            ai_cmd::ai_read_dropped_files,
            ai_cmd::ai_skill_commands,
            ai_cmd::ai_skill_text,
            ai_cmd::ai_host_list,
            ai_cmd::ai_host_read,
            allowances::ai_allowances_list,
            allowances::ai_allowance_add,
            allowances::ai_allowance_remove,
            memory_cmd::ai_memories_list,
            memory_cmd::ai_memory_save,
            memory_cmd::ai_memory_delete,
            memory_cmd::ai_memories_delete_all,
            skills::skills_list,
            skills::skill_get,
            skills::skill_builtin_get,
            skills::skill_save,
            skills::skill_delete,
            skills::skill_set_enabled,
            skills::skill_import_preview,
            skills::skill_import,
            skills::skill_export,
            mcp_cmd::mcp_servers_list,
            mcp_cmd::mcp_server_save,
            mcp_cmd::mcp_server_delete,
            mcp_cmd::mcp_server_show_value,
            mcp_cmd::mcp_server_set_enabled,
            mcp_cmd::mcp_server_status,
            mcp_cmd::mcp_server_start,
            mcp_cmd::mcp_server_stop,
            mcp_cmd::mcp_set_always_allow,
            mcp_cmd::mcp_tool_info,
            mcp_cmd::mcp_proxy_info,
            mcp_cmd::mcp_warm,
            mcp_cmd::mcp_prompt_get,
            mcp_cmd::mcp_resource_read,
            mcp_cmd::mcp_import_preview,
            mcp_cmd::mcp_import,
            mcp_cmd::mcp_export,
        ])
        .events(collect_events![
            dto::VaultLockedEvent,
            dto::SyncStatus,
            dto::VaultChangedEvent,
            dto::HostKeyPrompt,
            dto::AuthPrompt,
            dto::AuthBanner,
            dto::AuthPromptClosed,
            dto::SessionStateEvent,
            dto::TransferProgressEvent,
            dto::RemoteEditEvent,
            dto::ConnectionsEvent,
            dto::ForwardsLostEvent,
            dto::McpStatusEvent,
            dto::WindowChromeEvent,
            dto::ZoomView,
            dto::LaunchEvent,
            dto::CliActivityEvent,
            dto::ClosePromptEvent,
            dto::QuitEvent,
            dto::NotificationTarget,
            dto::TrayUpdateEvent,
            dto::AppMenuEvent,
        ])
}

/// Development builds skip this to run beside the installed app, unless `HATOBA_SINGLE_INSTANCE` is
/// set.
fn single_instance() -> bool {
    !cfg!(debug_assertions) || std::env::var_os("HATOBA_SINGLE_INSTANCE").is_some()
}

pub fn run() {
    if launch::uninstall_command() {
        return;
    }
    let builder = specta_builder();

    let mut app = tauri::Builder::default();
    // First, so a second launch quits before the other plugins start.
    if single_instance() {
        app = app.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            launch::forwarded(app, argv);
        }));
    }
    app.plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(builder.invoke_handler())
        .setup(move |app| {
            builder.mount_events(app);
            let handle = app.handle().clone();

            // The vault holds device-local state, so keep it out of the roaming profile.
            let data_dir = app.path().app_local_data_dir()?;
            let log_dir = app.path().app_log_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            std::fs::create_dir_all(&log_dir)?;
            if let Some(guard) = logging::init(&log_dir) {
                // Keep the non-blocking log writer alive for the life of the app.
                app.manage(guard);
            }

            let vault_path = data_dir.join("vault.db");
            if !vault_path.exists() {
                update::note_fresh_install(&data_dir, &app.package_info().version.to_string());
            }
            let vault = hatoba_core::vault::Vault::open(&vault_path)?;
            let (window, mica) = platform::window::create_main_window(&handle)?;
            app.manage(state::AppState::new(vault, mica));
            // Copies of edited files that a crash left behind go.
            app.state::<state::AppState>().edits.init(&data_dir);
            // The page opens at this device's zoom, before the window shows.
            let zoom = app.state::<state::AppState>().ui_zoom();
            if let Err(e) = platform::window::apply_zoom(&window, zoom) {
                tracing::warn!("could not apply the interface zoom: {e}");
            }
            app.state::<state::AppState>()
                .mcp
                .set_events(std::sync::Arc::new(mcp_cmd::AppMcpEvents(handle.clone())));

            launch::queue_startup(&data_dir);
            cli::restore(&app.state::<state::AppState>());
            platform::autostart::restore();
            cli_access::sync(&handle);

            notification::init(&handle);
            #[cfg(target_os = "macos")]
            app.on_menu_event(app_menu::on_event);
            lock::spawn_watchers(handle.clone());
            sync::spawn_scheduler(handle.clone());
            #[cfg(not(target_os = "macos"))]
            {
                tray::refresh_close_action(&app.state::<state::AppState>());
                tray::init(&handle);
            }
            platform::window::show_main(&handle);
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Focused(true) => {
                sync::trigger(window.app_handle(), sync::Trigger::Focus);
                #[cfg(target_os = "linux")]
                tray::refresh_host();
            }
            // Another screen may allow less zoom, or more of the device's preference.
            tauri::WindowEvent::Moved(_) | tauri::WindowEvent::ScaleFactorChanged { .. }
                if window.label() == platform::window::MAIN =>
            {
                let app = window.app_handle();
                let Some(webview) = app.get_webview_window(platform::window::MAIN) else {
                    return;
                };
                let percent = || {
                    app.try_state::<state::AppState>()
                        .map_or(100, |s| s.ui_zoom())
                };
                if let Some(zoom) = platform::window::follow_screen(&webview, percent) {
                    let _ = tauri_specta::Event::emit(&zoom, app);
                }
            }
            #[cfg(target_os = "windows")]
            tauri::WindowEvent::Resized(_) if window.label() == platform::window::MAIN => {
                platform::window::follow_minimized(window);
            }
            // The AI panel may read the files of the last drop, and no others. Nothing takes drops
            // behind the lock screen.
            tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) => {
                if let Some(state) = window.app_handle().try_state::<state::AppState>()
                    && state.is_unlocked()
                {
                    state.dropped.record(paths);
                }
            }
            // macOS: the red button hides the window and keeps the app, its sessions and the
            // vault running, like other Mac apps. A destroyed last window would exit the app.
            // The Dock icon brings the window back (`RunEvent::Reopen`); Cmd+Q still quits.
            #[cfg(target_os = "macos")]
            tauri::WindowEvent::CloseRequested { api, .. }
                if window.label() == platform::window::MAIN =>
            {
                api.prevent_close();
                platform::window::hide_main(window.clone());
            }
            #[cfg(not(target_os = "macos"))]
            tauri::WindowEvent::CloseRequested { api, .. }
                if window.label() == platform::window::MAIN =>
            {
                tray::close_requested(window, api);
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while building Hatoba")
        .run(|app, event| match event {
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                // An update's restart cannot wait, so the frontend asks before it starts the
                // install.
                if code != Some(tauri::RESTART_EXIT_CODE) && quit::asks(app) {
                    api.prevent_exit();
                } else if let Some(state) = app.try_state::<state::AppState>() {
                    state.updates.exit_requested(code);
                }
            }
            tauri::RunEvent::Exit => {
                if let Some(state) = app.try_state::<state::AppState>() {
                    tauri::async_runtime::block_on(state.mcp.shutdown());
                    for (_, live) in state.local.take_all() {
                        live.close();
                    }
                    state.close_device_tabs();
                    state.edits.shutdown();
                }
                update::install_on_quit(app);
            }
            // macOS: a Dock click shows the window again. Every click counts, including one while
            // the window still leaves fullscreen and is visible, so it cancels a pending hide;
            // showing a visible window changes nothing.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => platform::window::reopen_main(app),
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    /// Regenerates `src/ipc/bindings.ts` from the Rust types
    /// (`cargo test -p hatoba-desktop export_bindings`).
    #[test]
    fn export_bindings() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/ipc/bindings.ts");
        super::specta_builder()
            .export(
                specta_typescript::Typescript::default().header(
                    "// Generated by tauri-specta from src-tauri. Do not edit.\n// @ts-nocheck\n",
                ),
                path,
            )
            .expect("export TypeScript bindings");
    }
}
