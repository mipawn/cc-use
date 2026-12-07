use crate::commands::desktop_connection::{
    desktop_connection_state_inner, DesktopClientKind, DesktopConnectionState,
    DesktopConnectionStatus,
};
use crate::db::Database;
use crate::models::ApiKey;
use crate::usage_stats::UsageAggregator;
use std::sync::{Arc, Mutex};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{MouseButtonState, TrayIconEvent},
    AppHandle, Emitter, Manager,
};

/// Tray menu labels for i18n
struct TrayLabels {
    open_main_window: &'static str,
    quit: &'static str,
    proxy_running: &'static str,
    proxy_stopped: &'static str,
    restart_proxy: &'static str,
    codex_desktop: &'static str,
    claude_desktop: &'static str,
    no_desktop_keys: &'static str,
    restore_official: &'static str,
    claude_code: &'static str,
    grok_build: &'static str,
    instance_running: &'static str,
    instance_launching: &'static str,
    instance_stale: &'static str,
}

const ZH_LABELS: TrayLabels = TrayLabels {
    open_main_window: "打开主界面",
    quit: "退出",
    proxy_running: "代理: ● 运行中",
    proxy_stopped: "代理: ○ 已停止",
    restart_proxy: "重启代理",
    codex_desktop: "Codex Desktop",
    claude_desktop: "Claude Desktop",
    no_desktop_keys: "暂无可用密钥",
    restore_official: "恢复官方配置",
    claude_code: "Claude Code",
    grok_build: "Grok Build",
    instance_running: "运行",
    instance_launching: "启动中",
    instance_stale: "失联",
};

const EN_LABELS: TrayLabels = TrayLabels {
    open_main_window: "Open Main Window",
    quit: "Quit",
    proxy_running: "Proxy: ● Running",
    proxy_stopped: "Proxy: ○ Stopped",
    restart_proxy: "Restart Proxy",
    codex_desktop: "Codex Desktop",
    claude_desktop: "Claude Desktop",
    no_desktop_keys: "No Available Keys",
    restore_official: "Restore Official Config",
    claude_code: "Claude Code",
    grok_build: "Grok Build",
    instance_running: "running",
    instance_launching: "launching",
    instance_stale: "stale",
};

fn get_labels() -> &'static TrayLabels {
    let locale = sys_locale::get_locale().unwrap_or_default();
    if locale.starts_with("zh") {
        &ZH_LABELS
    } else {
        &EN_LABELS
    }
}

/// Menu id of the first tray entry. It is a fixed action rather than a
/// visibility-dependent show/hide toggle.
const OPEN_MAIN_WINDOW_ITEM_ID: &str = "open_main_window";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayWindowAction {
    OpenMainWindow,
}

/// The primary tray entry: hidden, minimized, unfocused and already-open
/// windows all get exactly this label and menu id.
fn primary_tray_item(labels: &TrayLabels) -> (&'static str, &'static str) {
    (OPEN_MAIN_WINDOW_ITEM_ID, labels.open_main_window)
}

fn tray_window_action(menu_id: &str) -> Option<TrayWindowAction> {
    if menu_id == OPEN_MAIN_WINDOW_ITEM_ID {
        Some(TrayWindowAction::OpenMainWindow)
    } else {
        None
    }
}

pub fn build_tray_menu(app: &AppHandle) -> Result<Menu<tauri::Wry>, tauri::Error> {
    let labels = get_labels();

    // Fixed "open main window" entry: show -> unminimize -> focus, no toggle.
    let (open_item_id, open_item_label) = primary_tray_item(labels);
    let open_window_item =
        MenuItem::with_id(app, open_item_id, open_item_label, true, None::<&str>)?;

    let sep1 = PredefinedMenuItem::separator(app)?;

    let db_state = app.state::<Arc<Mutex<Database>>>();
    let db_arc = db_state.inner().clone();
    let proxy_running = crate::commands::proxy::is_proxy_running(&db_arc);
    let status_label = if proxy_running {
        labels.proxy_running
    } else {
        labels.proxy_stopped
    };
    let proxy_status_item =
        MenuItem::with_id(app, "proxy_status", status_label, false, None::<&str>)?;
    let (claude_instance_status, grok_instance_status) =
        collect_instance_status_labels(app, labels);
    let claude_instance_item = MenuItem::with_id(
        app,
        "instances:claude_code",
        claude_instance_status,
        false,
        None::<&str>,
    )?;
    let grok_instance_item = MenuItem::with_id(
        app,
        "instances:grok",
        grok_instance_status,
        false,
        None::<&str>,
    )?;

    let proxy_restart_item = MenuItem::with_id(
        app,
        "restart_proxy",
        labels.restart_proxy,
        true,
        None::<&str>,
    )?;

    let sep2 = PredefinedMenuItem::separator(app)?;

    let codex_submenu = build_desktop_client_submenu(
        app,
        "codex",
        labels.codex_desktop,
        labels,
        collect_desktop_key_menu_items(app, "codex"),
    )?;
    let claude_desktop_submenu = build_desktop_client_submenu(
        app,
        "claude_desktop",
        labels.claude_desktop,
        labels,
        collect_desktop_key_menu_items(app, "claude_desktop"),
    )?;

    let sep3 = PredefinedMenuItem::separator(app)?;

    // Quit
    let quit_item = MenuItem::with_id(app, "quit", labels.quit, true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_window_item,
            &sep1,
            &proxy_status_item,
            &claude_instance_item,
            &grok_instance_item,
            &proxy_restart_item,
            &sep2,
            &codex_submenu,
            &claude_desktop_submenu,
            &sep3,
            &quit_item,
        ],
    )?;

    Ok(menu)
}

fn collect_instance_status_labels(app: &AppHandle, labels: &TrayLabels) -> (String, String) {
    let db_state = app.state::<Arc<Mutex<Database>>>();
    let db_arc = db_state.inner().clone();
    let instances = db_arc
        .lock()
        .ok()
        .and_then(|db| db.managed_instance_list_active().ok())
        .unwrap_or_default();

    let format_status = |cli_type: &str, client_label: &str| {
        let mut running = 0;
        let mut launching = 0;
        let mut stale = 0;
        for instance in &instances {
            let normalized_cli_type = normalize_client_kind(&instance.cli_type);
            if normalized_cli_type != cli_type {
                continue;
            }
            match instance.status.as_str() {
                "running" => running += 1,
                "launching" => launching += 1,
                "stale" => stale += 1,
                _ => {}
            }
        }
        format!(
            "{}: {} {} · {} {} · {} {}",
            client_label,
            running,
            labels.instance_running,
            launching,
            labels.instance_launching,
            stale,
            labels.instance_stale,
        )
    };

    (
        format_status("claude_code", labels.claude_code),
        format_status("grok", labels.grok_build),
    )
}

#[derive(Clone)]
struct DesktopKeyMenuItem {
    provider_id: String,
    provider_name: String,
    key_id: String,
    key_label: String,
    is_current: bool,
}

fn build_desktop_client_submenu(
    app: &AppHandle,
    client_kind: &str,
    label: &str,
    labels: &TrayLabels,
    keys: Vec<DesktopKeyMenuItem>,
) -> Result<Submenu<tauri::Wry>, tauri::Error> {
    let submenu = Submenu::with_id(app, format!("desktop:{client_kind}"), label, true)?;

    if keys.is_empty() {
        let empty_item = MenuItem::with_id(
            app,
            format!("desktop:{client_kind}:empty"),
            labels.no_desktop_keys,
            false,
            None::<&str>,
        )?;
        submenu.append(&empty_item)?;
    } else {
        for key in keys {
            let item = CheckMenuItem::with_id(
                app,
                format!(
                    "desktop_switch:{}:{}:{}",
                    client_kind, key.provider_id, key.key_id
                ),
                format!("{} / {}", key.provider_name, key.key_label),
                true,
                key.is_current,
                None::<&str>,
            )?;
            submenu.append(&item)?;
        }
    }

    submenu.append(&PredefinedMenuItem::separator(app)?)?;
    let restore_item = MenuItem::with_id(
        app,
        format!("desktop_restore:{client_kind}"),
        labels.restore_official,
        true,
        None::<&str>,
    )?;
    submenu.append(&restore_item)?;

    Ok(submenu)
}

fn collect_desktop_key_menu_items(app: &AppHandle, client_kind: &str) -> Vec<DesktopKeyMenuItem> {
    let db_state = app.state::<Arc<Mutex<Database>>>();
    let db_arc = db_state.inner().clone();
    let Ok(db) = db_arc.lock() else {
        return Vec::new();
    };

    let kind = match client_kind {
        "codex" => DesktopClientKind::Codex,
        "claude_desktop" => DesktopClientKind::ClaudeDesktop,
        _ => return Vec::new(),
    };
    let state = desktop_connection_state_inner(&db, kind).ok();
    desktop_key_menu_items_from_state(&db, client_kind, state.as_ref())
}

fn desktop_key_menu_items_from_state(
    db: &Database,
    client_kind: &str,
    state: Option<&DesktopConnectionState>,
) -> Vec<DesktopKeyMenuItem> {
    let providers = db.provider_list().unwrap_or_default();
    let current_key_id = state.and_then(current_desktop_key_id);
    let mut items = Vec::new();

    for provider in providers.into_iter().filter(|p| p.is_active) {
        let keys = db.api_key_list(&provider.id).unwrap_or_default();
        for key in keys {
            if !key_available_for_client(&key, client_kind) {
                continue;
            }
            items.push(DesktopKeyMenuItem {
                provider_id: provider.id.clone(),
                provider_name: provider.name.clone(),
                key_id: key.id.clone(),
                key_label: key
                    .alias
                    .clone()
                    .unwrap_or_else(|| mask_key_value(&key.value)),
                is_current: current_key_id == Some(key.id.as_str()),
            });
        }
    }

    items
}

fn current_desktop_key_id(state: &DesktopConnectionState) -> Option<&str> {
    if state.status != DesktopConnectionStatus::TakenOver {
        return None;
    }
    state.route.as_ref().map(|route| route.api_key_id.as_str())
}

fn key_available_for_client(key: &ApiKey, client_kind: &str) -> bool {
    key.is_active
        && !key.is_exhausted
        && key
            .types
            .iter()
            .any(|type_name| normalize_client_kind(type_name) == client_kind)
}

fn normalize_client_kind(type_name: &str) -> &'static str {
    match type_name {
        "claude" | "claude_code" => "claude_code",
        "codex" => "codex",
        "grok" => "grok",
        "claude_desktop" => "claude_desktop",
        _ => "claude_code",
    }
}

fn mask_key_value(value: &str) -> String {
    let trimmed = value.trim();
    let tail: String = trimmed
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail.len() < 6 {
        "Untitled Key".to_string()
    } else {
        format!("...{}", tail)
    }
}

pub fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let tray = app.tray_by_id("main").ok_or("No tray icon found")?;

    // On macOS, enforce dedicated white-plate tray icon at runtime.
    // This keeps the current larger shape while preserving the white background.
    #[cfg(target_os = "macos")]
    {
        // Using a 22x22 RGBA on Retina will be upscaled and look blurry.
        // Pick the appropriate raw asset based on monitor scale factor.
        const TRAY_1X: &[u8] = include_bytes!("../icons/tray.rgba");
        const TRAY_2X: &[u8] = include_bytes!("../icons/tray@2x.rgba");

        let scale_factor = app
            .primary_monitor()
            .ok()
            .flatten()
            .map(|m| m.scale_factor())
            .unwrap_or(1.0);

        let (bytes, w, h) = if scale_factor >= 1.5 {
            (TRAY_2X, 44, 44)
        } else {
            (TRAY_1X, 22, 22)
        };

        let img = tauri::image::Image::new(bytes, w, h);
        let _ = tray.set_icon(Some(img));
        let _ = tray.set_icon_as_template(false);
    }

    // Build initial menu
    let menu = build_tray_menu(app)?;
    tray.set_menu(Some(menu))?;
    tray.set_tooltip(Some("CC Use"))?;
    apply_tray_badge(app);
    #[cfg(target_os = "macos")]
    let _ = tray.set_show_menu_on_left_click(true);

    // Handle menu events
    let app_handle = app.clone();
    tray.on_menu_event(move |_app, event| {
        let id = event.id().as_ref();
        handle_menu_event(&app_handle, id);
    });

    // Refresh state whenever the user interacts with the tray icon. This
    // covers the common "open the tray to check status" path even when the
    // main window never gains focus.
    let app_handle = app.clone();
    tray.on_tray_icon_event(move |_tray, event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            refresh_tray_menu(&app_handle);
        }
    });

    // Badge maintenance must stay independent from menu rebuilding. Running
    // the full menu path on the app event thread previously made the midnight
    // reset depend on menu construction completing. The dedicated badge path
    // performs its database work off-thread and only dispatches set_title back
    // to the event thread, so a day rollover clears yesterday's usage even
    // when there are no new requests and the window remains hidden.
    start_badge_maintenance_loop(app.clone());

    Ok(())
}

fn start_badge_maintenance_loop(app: AppHandle) {
    std::thread::spawn(move || {
        let mut observed_day = chrono::Local::now().date_naive();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(30));
            let current_day = chrono::Local::now().date_naive();
            if did_local_day_roll_over(observed_day, current_day) {
                log::info!(
                    "Tray usage day rolled over ({} -> {}); clearing yesterday's badge",
                    observed_day,
                    current_day
                );
                observed_day = current_day;
            }
            refresh_tray_badge(&app);
        }
    });
}

fn did_local_day_roll_over(
    observed_day: chrono::NaiveDate,
    current_day: chrono::NaiveDate,
) -> bool {
    observed_day != current_day
}

fn handle_menu_event(app: &AppHandle, id: &str) {
    // The primary entry opens the main window regardless of hidden, minimized,
    // unfocused or already-open state. `show_main_window` does show ->
    // unminimize -> focus without navigating or recreating the window.
    if let Some(TrayWindowAction::OpenMainWindow) = tray_window_action(id) {
        show_main_window(app);
        return;
    }

    match id {
        "restart_proxy" => {
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let db_state = app_handle.state::<Arc<Mutex<Database>>>();
                let _ =
                    crate::commands::proxy::proxy_restart_inner(&db_state.inner().clone()).await;
                // Emit proxy status change to frontend
                let status = {
                    let db_state = app_handle.state::<Arc<Mutex<Database>>>();
                    crate::commands::proxy::proxy_status_inner(&db_state.inner().clone())
                }
                .unwrap_or(crate::models::ProxyStatus {
                    is_running: false,
                    port: 12345,
                    request_count: 0,
                    last_error: None,
                });
                let _ = app_handle.emit("proxy:statusChanged", &status);
                refresh_tray(&app_handle);
            });
        }
        id if id.starts_with("desktop_switch:") => {
            let parts: Vec<&str> = id.splitn(4, ':').collect();
            if parts.len() == 4 {
                switch_desktop_key(app, parts[1], parts[2].to_string(), parts[3].to_string());
            }
        }
        id if id.starts_with("desktop_restore:") => {
            let client_kind = id.strip_prefix("desktop_restore:").unwrap_or_default();
            restore_desktop_config(app, client_kind);
        }
        "quit" => {
            // Stop proxy before quitting
            let app_handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let db_state = app_handle.state::<Arc<Mutex<Database>>>();
                let _ = crate::commands::proxy::proxy_stop_inner(&db_state.inner().clone()).await;
            });
            std::process::exit(0);
        }
        _ => {}
    }
}

fn switch_desktop_key(app: &AppHandle, client_kind: &str, provider_id: String, api_key_id: String) {
    let app_handle = app.clone();
    let client_kind = client_kind.to_string();
    tauri::async_runtime::spawn(async move {
        let result = match client_kind.as_str() {
            "codex" => {
                let db_state = app_handle.state::<Arc<Mutex<Database>>>();
                let db_arc = db_state.inner().clone();
                crate::commands::codex_config::codex_config_takeover_inner(
                    &db_arc,
                    provider_id,
                    api_key_id.clone(),
                )
                .await
                .map(|_| ())
            }
            "claude_desktop" => {
                let db_state = app_handle.state::<Arc<Mutex<Database>>>();
                let db_arc = db_state.inner().clone();
                crate::commands::claude_desktop_config::claude_desktop_config_takeover_inner(
                    &db_arc,
                    provider_id,
                    api_key_id.clone(),
                )
                .map(|_| ())
            }
            _ => Err("Unsupported desktop client".to_string()),
        };

        if let Err(error) = result {
            log::error!("Desktop client switch failed: {}", error);
        }
        refresh_tray(&app_handle);
    });
}

fn restore_desktop_config(app: &AppHandle, client_kind: &str) {
    let app_handle = app.clone();
    let client_kind = client_kind.to_string();
    tauri::async_runtime::spawn(async move {
        let db_state = app_handle.state::<Arc<Mutex<Database>>>();
        let db_arc = db_state.inner().clone();
        drop(db_state);
        let result = match client_kind.as_str() {
            "codex" => {
                crate::commands::codex_config::codex_config_restore_inner(&db_arc).map(|_| ())
            }
            "claude_desktop" => {
                crate::commands::claude_desktop_config::claude_desktop_config_restore_inner(&db_arc)
                    .map(|_| ())
            }
            _ => Err("Unsupported desktop client".to_string()),
        };

        if let Err(error) = result {
            log::error!("Desktop client restore failed: {}", error);
        }
        refresh_tray(&app_handle);
    });
}

/// Show and focus the main window without ever bringing the app back to the Dock.
/// Used by the tray menu and by `RunEvent::Reopen` (Finder/Spotlight).
pub fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
    refresh_tray_menu(app);
}

pub fn refresh_tray_menu(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id("main") {
        if let Ok(menu) = build_tray_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    refresh_tray_badge(app);
}

pub fn refresh_tray_badge(app: &AppHandle) {
    // Database aggregation can run off-thread, but tray/window mutations must
    // be dispatched back to Tauri's main event thread.
    let worker_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let badge_text = calculate_tray_badge_text(&worker_app);
        let main_app = worker_app.clone();
        let dispatch_app = worker_app.clone();
        if let Err(error) = dispatch_app.run_on_main_thread(move || {
            apply_tray_badge_text(&main_app, &badge_text);
        }) {
            log::warn!("Failed to schedule tray badge update: {}", error);
        }
    });
}

fn refresh_tray(app: &AppHandle) {
    refresh_tray_menu(app);
}

fn apply_tray_badge(app: &AppHandle) {
    let badge_text = calculate_tray_badge_text(app);
    apply_tray_badge_text(app, &badge_text);
}

fn apply_tray_badge_text(app: &AppHandle, badge_text: &str) {
    if let Some(tray) = app.tray_by_id("main") {
        // tray-icon 0.24's macOS implementation treats `None` as a no-op,
        // so it leaves yesterday's title visible when today's usage is zero.
        // An explicit empty string updates NSStatusItem and reliably clears it.
        if let Err(error) = tray.set_title(tray_title_for_badge(badge_text)) {
            log::warn!("Failed to update tray badge: {}", error);
        }
    }

    // Dock badge is intentionally kept clear; the usage hint lives only in the tray.
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_badge_label(None);
    }
}

fn tray_title_for_badge(badge_text: &str) -> Option<&str> {
    Some(badge_text)
}

fn calculate_tray_badge_text(app: &AppHandle) -> String {
    let db_state = app.state::<Arc<Mutex<Database>>>();
    let db_arc = db_state.inner().clone();

    let today_tokens = {
        let Ok(db) = db_arc.lock() else {
            return UsageAggregator::calculate_badge(0).to_display_text();
        };
        db.request_log_get_overview()
            .map(|overview| overview.today_tokens)
            .unwrap_or(0)
    };

    UsageAggregator::calculate_badge(today_tokens).to_display_text()
}

#[cfg(test)]
mod tests {
    use super::{
        did_local_day_roll_over, key_available_for_client, mask_key_value, normalize_client_kind,
        primary_tray_item, tray_title_for_badge, tray_window_action, TrayWindowAction, EN_LABELS,
        OPEN_MAIN_WINDOW_ITEM_ID, ZH_LABELS,
    };
    use crate::models::ApiKey;

    fn api_key(types: Vec<&str>, is_active: bool, is_exhausted: bool) -> ApiKey {
        ApiKey {
            query_config: None,
            usage_script: None,
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            alias: None,
            value: "sk-test-123456".to_string(),
            types: types.into_iter().map(|t| t.to_string()).collect(),
            priority: 0,
            is_exhausted,
            is_active,
            config: None,
            usage_type: "none".to_string(),
            usage_url: None,
            usage_path: None,
            usage_headers: None,
            cached_usage: None,
            last_usage_checked_at: None,
            model_mapping: None,
            client_configs: None,
            access_token: None,
            account_user_id: None,
            custom_usage_script: None,
        }
    }

    #[test]
    fn detects_local_day_rollover_without_waiting_for_a_request() {
        let day_one = chrono::NaiveDate::from_ymd_opt(2026, 8, 9).unwrap();
        let day_two = chrono::NaiveDate::from_ymd_opt(2026, 8, 10).unwrap();
        assert!(!did_local_day_roll_over(day_one, day_one));
        assert!(did_local_day_roll_over(day_one, day_two));
    }

    #[test]
    fn primary_tray_entry_is_a_fixed_open_main_window_action() {
        // The first entry takes no window-visibility input: hidden, minimized,
        // unfocused and already-open windows all get the same id and label.
        for labels in [&ZH_LABELS, &EN_LABELS] {
            let (menu_id, label) = primary_tray_item(labels);
            assert_eq!(menu_id, OPEN_MAIN_WINDOW_ITEM_ID);
            assert_eq!(menu_id, "open_main_window");
            assert!(!label.trim().is_empty());
            assert_eq!(
                tray_window_action(menu_id),
                Some(TrayWindowAction::OpenMainWindow)
            );
            // Calling it twice describes the same fixed entry (no toggle state).
            assert_eq!(primary_tray_item(labels), (menu_id, label));
        }
        assert_eq!(ZH_LABELS.open_main_window, "打开主界面");
        assert_eq!(EN_LABELS.open_main_window, "Open Main Window");
    }

    #[test]
    fn removed_toggle_entry_is_not_a_window_action() {
        // The previous visibility-dependent "show/hide window" item is gone;
        // its old id must not silently keep toggling the window.
        assert_eq!(tray_window_action("toggle_window"), None);
        assert_eq!(tray_window_action("quit"), None);
        assert_eq!(tray_window_action(""), None);
    }

    #[test]
    fn empty_badge_uses_an_explicit_title_to_clear_macos_status_item() {
        assert_eq!(tray_title_for_badge(""), Some(""));
        assert_eq!(tray_title_for_badge("8.4M"), Some("8.4M"));
    }

    #[test]
    fn desktop_key_support_requires_matching_active_non_exhausted_key() {
        assert!(key_available_for_client(
            &api_key(vec!["codex", "claude_desktop"], true, false),
            "codex"
        ));
        assert!(key_available_for_client(
            &api_key(vec!["codex", "claude_desktop"], true, false),
            "claude_desktop"
        ));
        assert!(!key_available_for_client(
            &api_key(vec!["claude_code"], true, false),
            "codex"
        ));
        assert!(!key_available_for_client(
            &api_key(vec!["codex"], false, false),
            "codex"
        ));
        assert!(!key_available_for_client(
            &api_key(vec!["codex"], true, true),
            "codex"
        ));
    }

    #[test]
    fn normalize_client_kind_matches_renderer_fallbacks() {
        assert_eq!(normalize_client_kind("claude"), "claude_code");
        assert_eq!(normalize_client_kind("unknown"), "claude_code");
        assert_eq!(normalize_client_kind("codex"), "codex");
        assert_eq!(normalize_client_kind("grok"), "grok");
        assert_eq!(normalize_client_kind("claude_desktop"), "claude_desktop");
    }

    #[test]
    fn key_value_mask_uses_tail_without_leaking_secret() {
        assert_eq!(mask_key_value("sk-test-123456"), "...123456");
        assert_eq!(mask_key_value("short"), "Untitled Key");
    }

    #[test]
    fn desktop_menu_uses_actual_route_after_ui_switch_restore_and_restart() {
        use crate::commands::{claude_desktop_config, codex_config, desktop_connection};
        use desktop_connection::{
            DesktopChangeSource, DesktopClientKind, DesktopConfigFiles, DesktopConnectionStatus,
        };
        use serde_json::json;

        for kind in [DesktopClientKind::Codex, DesktopClientKind::ClaudeDesktop] {
            let temp = tempfile::TempDir::new().unwrap();
            let db = crate::db::Database::new_in_memory().unwrap();
            let provider = db
                .provider_create(
                    &serde_json::from_value(json!({
                        "name": "Tray fixture", "baseUrl": "http://127.0.0.1:1"
                    }))
                    .unwrap(),
                )
                .unwrap();
            let make_key =
                |alias| {
                    db.api_key_create(&serde_json::from_value(json!({
                "providerId": provider.id, "value": "synthetic-key-value", "alias": alias,
                "types": [kind.as_str()], "isActive": true
            })).unwrap()).unwrap()
                };
            let first = make_key("historical choice");
            let second = make_key("actual choice");
            let legacy_setting = format!("{}_last_api_key_id", kind.as_str());
            db.settings_set_value(&legacy_setting, &first.id).unwrap();
            let codex = codex_config::CodexConfigManager::for_test(temp.path());
            let claude = claude_desktop_config::ClaudeDesktopConfigManager::for_test(temp.path());
            let catalog = r#"{"models":[{"slug":"fixture-model","display_name":"Fixture"}]}"#;
            let apply = |key: &str| {
                match kind {
                    DesktopClientKind::Codex => codex_config::codex_apply_with_catalog(
                        &db,
                        &codex,
                        &provider.id,
                        key,
                        "fixture-model",
                        catalog,
                        1,
                    ),
                    DesktopClientKind::ClaudeDesktop => {
                        claude_desktop_config::claude_apply_with_manager(
                            &db,
                            &provider.id,
                            key,
                            &claude,
                            DesktopChangeSource::User,
                        )
                    }
                }
                .unwrap()
            };
            let read = || match kind {
                DesktopClientKind::Codex => desktop_connection::read_state(
                    &db,
                    kind,
                    &codex,
                    DesktopConnectionStatus::Error,
                ),
                DesktopClientKind::ClaudeDesktop => desktop_connection::read_state(
                    &db,
                    kind,
                    &claude,
                    DesktopConnectionStatus::Error,
                ),
            };
            let checked = |state: &desktop_connection::DesktopConnectionState| {
                super::desktop_key_menu_items_from_state(&db, kind.as_str(), Some(state))
                    .into_iter()
                    .filter(|item| item.is_current)
                    .map(|item| item.key_id)
                    .collect::<Vec<_>>()
            };
            assert_eq!(read().status, DesktopConnectionStatus::NotFound);
            assert!(checked(&read()).is_empty());
            apply(&first.id);
            assert_eq!(checked(&read()), vec![first.id.clone()]);
            apply(&second.id);
            // Independent state read + menu reconstruction models tray reopening.
            assert_eq!(checked(&read()), vec![second.id.clone()]);
            assert_eq!(
                db.settings_get_value(&legacy_setting).unwrap(),
                Some(first.id.clone())
            );

            let token = match kind {
                DesktopClientKind::Codex => codex.inspect().unwrap().token,
                DesktopClientKind::ClaudeDesktop => claude.inspect().unwrap().token,
            }
            .unwrap();
            db.proxy_session_revoke(&token, "fixture", &chrono::Utc::now().to_rfc3339())
                .unwrap();
            assert_eq!(read().status, DesktopConnectionStatus::Unknown);
            assert!(checked(&read()).is_empty());
            apply(&second.id);
            match kind {
                DesktopClientKind::Codex => {
                    desktop_connection::restore_with_config(&db, kind, &codex, || {
                        codex
                            .restore(None)
                            .map_err(|_| "fixture restore failed".into())
                    })
                }
                DesktopClientKind::ClaudeDesktop => {
                    desktop_connection::restore_with_config(&db, kind, &claude, || {
                        claude
                            .restore()
                            .map_err(|_| "fixture restore failed".into())
                    })
                }
            }
            .unwrap();
            assert_eq!(read().status, DesktopConnectionStatus::Official);
            assert!(checked(&read()).is_empty());

            let path = match kind {
                DesktopClientKind::Codex => codex.files()[0].clone(),
                DesktopClientKind::ClaudeDesktop => claude.files()[0].clone(),
            };
            std::fs::write(path, "invalid-fixture-configuration").unwrap();
            assert_eq!(read().status, DesktopConnectionStatus::Error);
            assert!(checked(&read()).is_empty());
            assert!(
                super::desktop_key_menu_items_from_state(&db, kind.as_str(), None)
                    .iter()
                    .all(|item| !item.is_current)
            );
        }
    }
}
