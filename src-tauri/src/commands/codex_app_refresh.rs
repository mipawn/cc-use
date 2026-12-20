//! Graceful refresh for Codex Desktop's embedded `app-server` subprocess.
//!
//! Codex Desktop reads `~/.codex/config.toml` and `model_catalog_json` when its
//! embedded `app-server` starts. Sending SIGTERM (never SIGKILL) lets the app
//! transparently spawn a fresh `app-server` with the updated catalog while
//! keeping windows, threads, and drafts intact.

use super::desktop_connection::{CodexAppRefreshResult, CodexAppRefreshStatus};

#[cfg(target_os = "macos")]
const POLL_INTERVAL_MS: u64 = 200;
#[cfg(target_os = "macos")]
const MAX_POLL_ATTEMPTS: usize = 30;

/// Extract PIDs of Codex Desktop's own embedded `app-server` processes from
/// `ps -axo pid=,ppid=,args=` output.
///
/// Strictly excludes:
/// - `exec-server` helper processes
/// - `app-server --listen ...` instances spawned by external tools / IDEs
/// - Standalone `codex` CLI processes outside the desktop app bundle
/// - PID <= 1 and `self_pid`
pub(crate) fn find_codex_app_server_pids_from_ps(ps_output: &str, self_pid: i32) -> Vec<i32> {
    let mut pids = Vec::new();
    for line in ps_output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(pid_str) = parts.next() else {
            continue;
        };
        let Some(_ppid_str) = parts.next() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<i32>() else {
            continue;
        };
        if pid <= 1 || pid == self_pid {
            continue;
        }

        // Everything after PID and PPID is the full command line.
        let rest_tokens: Vec<&str> = parts.collect();
        if rest_tokens.is_empty() {
            continue;
        }
        let args_joined = rest_tokens.join(" ");
        let is_desktop_bundle = args_joined.contains("/ChatGPT.app/Contents/")
            || args_joined.contains("/Codex.app/Contents/")
            || args_joined.contains("/CodexCLI.app/Contents/MacOS/codex");
        if !is_desktop_bundle {
            continue;
        }

        // Inspect tokens after the executable path (which itself may contain spaces).
        let Some(exe_end_idx) = rest_tokens.iter().position(|tok| {
            let lower = tok.to_ascii_lowercase();
            lower.ends_with("/codex") || lower == "codex"
        }) else {
            continue;
        };
        let exe_path = rest_tokens[..=exe_end_idx].join(" ");
        // Require the executable itself (not a wrapper like `/bin/sh -c ...` or `lldb ...`)
        // to be the desktop bundle's `codex` binary.
        let is_direct_desktop_exe = exe_path.starts_with('/')
            && !exe_path.contains(" /")
            && !exe_path.contains(" -")
            && (exe_path.contains("/ChatGPT.app/Contents/")
                || exe_path.contains("/Codex.app/Contents/")
                || exe_path.ends_with("/CodexCLI.app/Contents/MacOS/codex"));
        if !is_direct_desktop_exe {
            continue;
        }
        let cmd_tokens = &rest_tokens[exe_end_idx + 1..];

        let has_app_server = cmd_tokens.contains(&"app-server");
        let has_exec_server = cmd_tokens.contains(&"exec-server");
        let has_listen_flag = cmd_tokens
            .iter()
            .any(|tok| *tok == "--listen" || tok.starts_with("--listen="));

        if has_app_server && !has_exec_server && !has_listen_flag {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

#[cfg(target_os = "macos")]
async fn list_codex_app_server_pids() -> Result<Vec<i32>, String> {
    let output = tokio::task::spawn_blocking(|| {
        std::process::Command::new("ps")
            .args(["-axo", "pid=,ppid=,args="])
            .output()
    })
    .await
    .map_err(|e| format!("Failed to join process listing task: {e}"))?
    .map_err(|e| format!("Failed to list processes: {e}"))?;
    if !output.status.success() {
        return Err("Process listing returned non-zero status".to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let self_pid = std::process::id() as i32;
    Ok(find_codex_app_server_pids_from_ps(&stdout, self_pid))
}

#[cfg(target_os = "macos")]
pub async fn refresh_codex_app_server() -> CodexAppRefreshResult {
    let old_pids = match list_codex_app_server_pids().await {
        Ok(pids) => pids,
        Err(err) => {
            log::warn!("codex app-server refresh failed to list processes: {err}");
            return CodexAppRefreshResult {
                status: CodexAppRefreshStatus::NeedReopen,
                restarted_pids: Vec::new(),
                new_pids: Vec::new(),
                message: Some(err),
            };
        }
    };

    if old_pids.is_empty() {
        return CodexAppRefreshResult {
            status: CodexAppRefreshStatus::AppNotRunning,
            restarted_pids: Vec::new(),
            new_pids: Vec::new(),
            message: None,
        };
    }

    let mut signaled_pids = Vec::new();
    for pid in &old_pids {
        // Safety: `pid` is strictly validated as > 1 and != self_pid, and matches
        // the desktop app's embedded `app-server` without `--listen`.
        let rc = unsafe { libc::kill(*pid, libc::SIGTERM) };
        if rc == 0 {
            signaled_pids.push(*pid);
        } else {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ESRCH) {
                continue;
            }
            log::warn!("codex app-server SIGTERM failed for pid {pid}: {err}");
        }
    }

    if signaled_pids.is_empty() {
        return CodexAppRefreshResult {
            status: CodexAppRefreshStatus::AppNotRunning,
            restarted_pids: Vec::new(),
            new_pids: Vec::new(),
            message: None,
        };
    }

    for _ in 0..MAX_POLL_ATTEMPTS {
        tokio::time::sleep(std::time::Duration::from_millis(POLL_INTERVAL_MS)).await;
        let Ok(current_pids) = list_codex_app_server_pids().await else {
            continue;
        };
        let all_old_gone = signaled_pids.iter().all(|pid| !current_pids.contains(pid));
        let new_pids: Vec<i32> = current_pids
            .into_iter()
            .filter(|pid| !old_pids.contains(pid))
            .collect();
        if all_old_gone && !new_pids.is_empty() {
            log::info!(
                "codex app-server refreshed without closing app: old={:?} new={:?}",
                signaled_pids,
                new_pids
            );
            return CodexAppRefreshResult {
                status: CodexAppRefreshStatus::Refreshed,
                restarted_pids: signaled_pids,
                new_pids,
                message: None,
            };
        }
    }

    log::warn!(
        "codex app-server did not respawn within {}ms after SIGTERM: old={:?}",
        POLL_INTERVAL_MS * MAX_POLL_ATTEMPTS as u64,
        signaled_pids
    );
    CodexAppRefreshResult {
        status: CodexAppRefreshStatus::NeedReopen,
        restarted_pids: signaled_pids,
        new_pids: Vec::new(),
        message: Some("Codex app-server did not respawn automatically".to_string()),
    }
}

#[cfg(not(target_os = "macos"))]
pub async fn refresh_codex_app_server() -> CodexAppRefreshResult {
    CodexAppRefreshResult {
        status: CodexAppRefreshStatus::NeedReopen,
        restarted_pids: Vec::new(),
        new_pids: Vec::new(),
        message: Some("Automatic app-server refresh is only supported on macOS".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_desktop_embedded_app_server() {
        let ps = "\
70647 70631 /Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex -c features.code_mode_host=true app-server --analytics-default-enabled -c features.statsig_gates=true
70676 70557 /Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex -c features.statsig_gates=true exec-server --concurrent-requests 32 --remote https://codex-cloud-environments.chatgpt.com/api
70800 12345 /Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex app-server --listen stdio://
70801 12345 /Applications/Codex.app/Contents/Resources/codex app-server --listen=stdio://
70802 12345 /opt/homebrew/bin/codex app-server
70803 70557 /Applications/Codex.app/Contents/Resources/codex app-server --analytics-default-enabled
70804 70557 /Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex app-server
70805 12345 /bin/sh -c /Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex app-server
70806 12345 /usr/bin/lldb /Applications/Codex.app/Contents/Resources/codex app-server
70807 70557 /Applications/ChatGPT Beta.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex app-server
1 0 /Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex app-server
";
        let pids = find_codex_app_server_pids_from_ps(ps, 70804);
        assert_eq!(pids, vec![70647, 70803, 70807]);
    }
}
