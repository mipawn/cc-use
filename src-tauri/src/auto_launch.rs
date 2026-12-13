//! Login-item (auto-launch on boot) management.
//!
//! Wraps the `auto-launch` crate so the rest of the app talks to a single
//! `AutoLaunch`-shaped helper instead of re-deriving the binary path on every
//! call. On macOS this explicitly uses a LaunchAgent plist (`~/Library/LaunchAgents`)
//! rather than AppleScript / `System Events`, avoiding `osascript` hangs and TCC
//! Automation permission prompts.

use auto_launch::{AutoLaunch, AutoLaunchBuilder};
use std::path::{Path, PathBuf};

/// Return the platform-appropriate login-item / LaunchAgent label.
///
/// On macOS, reverse-DNS labels match `com.mipawn.cc-use(.dev).daemon.plist`
/// and `tauri.conf.json`.
fn app_name() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if cfg!(debug_assertions) {
            "com.mipawn.cc-use.dev"
        } else {
            "com.mipawn.cc-use"
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if cfg!(debug_assertions) {
            "CC Use Dev"
        } else {
            "CC Use"
        }
    }
}

fn build_for_path(app_name: &str, exe: &Path) -> Result<AutoLaunch, String> {
    AutoLaunchBuilder::new()
        .set_app_name(app_name)
        .set_app_path(&exe.to_string_lossy())
        .set_use_launch_agent(true)
        .build()
        .map_err(|e| e.to_string())
}

/// Build an `AutoLaunch` handle for the current executable.
fn build() -> Result<AutoLaunch, String> {
    let exe: PathBuf = std::env::current_exe().map_err(|e| e.to_string())?;
    build_for_path(app_name(), &exe)
}

/// Enable auto-launch at login. Idempotent — returns Ok if already enabled.
pub fn enable() -> Result<(), String> {
    let al = build()?;
    al.enable().map_err(|e| e.to_string())
}

/// Disable auto-launch at login. Idempotent — returns Ok if already disabled.
pub fn disable() -> Result<(), String> {
    let al = build()?;
    al.disable().map_err(|e| e.to_string())
}

/// Returns whether the app is registered as a login item.
pub fn is_enabled() -> Result<bool, String> {
    let al = build()?;
    al.is_enabled().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::build_for_path;
    use std::path::Path;

    #[test]
    fn macos_uses_launch_agent_without_rewriting_app_name() {
        let al = build_for_path(
            "com.mipawn.cc-use",
            Path::new("/Applications/CC Use.app/Contents/MacOS/cc-use"),
        )
        .expect("build AutoLaunch");
        // In AppleScript mode, `auto-launch` overwrites `app_name` to the
        // executable basename (`cc-use`); LaunchAgent mode preserves it.
        assert_eq!(al.get_app_name(), "com.mipawn.cc-use");
    }
}
