//! The per-key quota query.
//!
//! Every quota and account-balance query lives on the key: each key holds its
//! own inference credential (`api_key`) and optional account credentials
//! (`access_token`, `account_user_id`), plus an independent `custom_usage_script`
//! so switching between built-in schemes (e.g. `newapi-key` <-> `newapi-account`)
//! and custom scripts never overwrites stored values.

use crate::models::{ApiKey, Provider};
use crate::services::query_script::ScriptLimits;
use crate::services::{balance_service, query_script};
use crate::shared_runtime::query_schemes;
use serde_json::Value;

/// Resolve the script text a key should execute given its `query_config`,
/// built-in scheme catalogue, and independent `custom_usage_script`.
pub fn effective_key_script(key: &ApiKey) -> Option<String> {
    if let Some(config) = key.query_config.as_ref() {
        if config.scheme_id == query_schemes::SCHEME_CUSTOM {
            return non_empty(key.custom_usage_script.as_deref())
                .or_else(|| non_empty(key.usage_script.as_deref()));
        }
        return query_schemes::scheme_script(&config.scheme_id)
            .or_else(|| non_empty(key.usage_script.as_deref()));
    }
    non_empty(key.usage_script.as_deref()).or_else(|| non_empty(key.custom_usage_script.as_deref()))
}

/// Run a key's own quota query.
pub async fn refresh_key_usage(key: &ApiKey, provider: &Provider) -> Result<Value, String> {
    refresh_key_usage_with_app(key, provider, None).await
}

pub(crate) async fn refresh_key_usage_with_app(
    key: &ApiKey,
    provider: &Provider,
    app: Option<&tauri::AppHandle>,
) -> Result<Value, String> {
    let config = query_schemes::effective_query_config(
        key.query_config.as_ref(),
        key.usage_script
            .as_deref()
            .or(key.custom_usage_script.as_deref()),
    );
    if let Some(config) = config {
        if !config.enabled {
            // The scheme and the script stay remembered; the switch says off.
            return Ok(disabled());
        }
    }

    let Some(script) = effective_key_script(key) else {
        return Ok(not_configured());
    };

    let vars = vars_for(key, provider);
    let transport = balance_service::QueryTransport::new(provider, &script, app);
    let usage = balance_service::run_with(
        &provider.base_url,
        &script,
        &vars,
        &ScriptLimits::default(),
        |request| transport.send(request),
    )
    .await?;

    let usage = finalize_key_usage(usage)?;

    Ok(envelope(usage))
}

/// The key-scope envelope.
///
/// The field names are the ones the key card and `UsageData` read. Windows
/// keep their own shape (with a label falling back to the id, so a period this
/// build has no name for is still renderable); groups stay empty because no
/// per-key service reports them.
fn envelope(usage: query_script::AccountUsage) -> Value {
    let windows: Vec<Value> = usage
        .windows
        .into_iter()
        .map(|window| {
            let label = window.label.unwrap_or_else(|| window.id.clone());
            serde_json::json!({
                "id": window.id,
                "label": label,
                "usedPercent": window.used_percent,
                "resetsAt": window.resets_at,
                "status": window.status,
            })
        })
        .collect();
    serde_json::json!({
        "usage": {
            "total": usage.total,
            "used": usage.used,
            "remaining": usage.remaining,
            "unit": usage.unit,
            "isUnlimited": usage.is_unlimited.unwrap_or(false),
            "expireAt": usage.expire_at,
            "windows": windows,
            "groups": [],
        },
        "isValid": usage.is_valid.unwrap_or(true),
        "invalidMessage": usage.invalid_message,
        "error": Value::Null,
    })
}

/// Build script variables from the key itself (never borrowing from the provider).
fn vars_for(key: &ApiKey, provider: &Provider) -> query_script::ScriptVars {
    query_script::ScriptVars {
        base_url: provider.base_url.trim_end_matches('/').to_string(),
        api_key: non_empty(Some(key.value.as_str())),
        access_token: non_empty(key.access_token.as_deref()),
        user_id: non_empty(key.account_user_id.as_deref()),
    }
}

/// Keep the per-key fields the answer may carry — amounts and metering
/// windows — and fail only when it carried neither.
///
/// "The service said nothing about this key" is a failure to fix, not a zero
/// to display; a real window answer is a real answer.
pub(super) fn finalize_key_usage(
    usage: query_script::AccountUsage,
) -> Result<query_script::AccountUsage, String> {
    if usage.is_valid == Some(false) {
        return Ok(usage);
    }
    let reported = usage.remaining.is_some()
        || usage.total.is_some()
        || usage.used.is_some()
        || usage.is_unlimited.is_some()
        || usage.expire_at.is_some()
        || !usage.windows.is_empty();
    if !reported {
        return Err("查询未返回当前密钥的额度".to_string());
    }
    Ok(usage)
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn not_configured() -> Value {
    serde_json::json!({
        "usage": Value::Null,
        "isValid": true,
        "invalidMessage": Value::Null,
        "error": "尚未配置额度查询",
    })
}

fn disabled() -> Value {
    serde_json::json!({
        "usage": Value::Null,
        "isValid": true,
        "invalidMessage": Value::Null,
        "error": "额度查询已关闭",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider() -> Provider {
        serde_json::from_value(serde_json::json!({
            "id": "p1",
            "name": "relay",
            "baseUrl": "https://relay.example.com/",
            "token": "tok-1",
            "walletBalanceUserId": "user-1",
            "walletBalanceType": "custom",
            "usageType": "none",
            "isActive": true,
            "sortOrder": 0
        }))
        .expect("provider fixture")
    }

    fn key(value: &str) -> ApiKey {
        serde_json::from_value(serde_json::json!({
            "id": "k1",
            "providerId": "p1",
            "value": value,
            "types": ["claude_code"],
            "priority": 0,
            "isExhausted": false,
            "isActive": true,
            "usageType": "none"
        }))
        .expect("key fixture")
    }

    /// The key's own value wins: a quota query is asking about that key.
    #[test]
    fn the_key_being_asked_about_is_the_credential_used() {
        let vars = vars_for(&key("sk-live"), &provider());

        assert_eq!(vars.api_key.as_deref(), Some("sk-live"));
        assert_eq!(vars.base_url, "https://relay.example.com");
    }

    /// The key's own value and own access_token/user_id are used; provider-level
    /// fields never leak into key variables.
    #[test]
    fn the_key_borrows_no_provider_account_credential() {
        let vars = vars_for(&key("sk-live"), &provider());

        assert_eq!(vars.access_token, None, "provider token must not leak in");
        assert_eq!(vars.user_id, None, "provider user id must not leak in");

        let mut with_account = key("sk-live");
        with_account.access_token = Some("key-acc-tok".to_string());
        with_account.account_user_id = Some("key-uid-9".to_string());
        let vars = vars_for(&with_account, &provider());
        assert_eq!(vars.access_token.as_deref(), Some("key-acc-tok"));
        assert_eq!(vars.user_id.as_deref(), Some("key-uid-9"));
    }

    #[test]
    fn a_key_without_a_script_says_so_instead_of_failing() {
        let envelope = not_configured();

        assert_eq!(envelope["error"], "尚未配置额度查询");
        assert!(envelope["usage"].is_null());
    }

    #[test]
    fn a_key_with_the_newapi_key_or_account_script_resolves_cleanly() {
        let provider = provider();
        let mut key = key("sk-live");
        key.query_config = Some(query_schemes::QueryConfig {
            enabled: true,
            scheme_id: query_schemes::SCHEME_NEWAPI_KEY.to_string(),
        });

        let script = effective_key_script(&key).expect("newapi key script");
        let vars = vars_for(&key, &provider);
        let resolved = balance_service::resolve(&script, &vars, &ScriptLimits::default())
            .expect("the shipped key script resolves");
        match resolved {
            query_script::ResolvedRequests::Single(req) => {
                assert_eq!(req.url, "https://relay.example.com/api/usage/token/");
            }
            _ => panic!("expected single request"),
        }

        // Switching to newapi-account uses key's own access_token & account_user_id.
        key.access_token = Some("acc-tok".to_string());
        key.account_user_id = Some("42".to_string());
        key.custom_usage_script =
            Some("({request:{url:'{{baseUrl}}/custom'},extractor:()=>({})})".to_string());
        key.query_config = Some(query_schemes::QueryConfig {
            enabled: true,
            scheme_id: query_schemes::SCHEME_NEWAPI_ACCOUNT.to_string(),
        });
        let account_script = effective_key_script(&key).expect("newapi account script");
        let vars = vars_for(&key, &provider);
        let resolved = balance_service::resolve(&account_script, &vars, &ScriptLimits::default())
            .expect("account script resolves with key's own credentials");
        match resolved {
            query_script::ResolvedRequests::Single(req) => {
                assert_eq!(req.url, "https://relay.example.com/api/user/self");
                assert_eq!(
                    req.headers.get("Authorization").map(String::as_str),
                    Some("acc-tok")
                );
                assert_eq!(
                    req.headers.get("New-Api-User").map(String::as_str),
                    Some("42")
                );
            }
            _ => panic!("expected single request"),
        }
    }

    #[test]
    fn switching_to_custom_scheme_reads_independent_custom_usage_script() {
        let mut key = key("sk-live");
        key.custom_usage_script = Some(
            "({request:{url:'{{baseUrl}}/my-custom'},extractor:()=>({remaining:1})})".to_string(),
        );
        key.query_config = Some(query_schemes::QueryConfig {
            enabled: true,
            scheme_id: query_schemes::SCHEME_NEWAPI_KEY.to_string(),
        });
        assert!(effective_key_script(&key)
            .unwrap()
            .contains("/api/usage/token/"));

        key.query_config = Some(query_schemes::QueryConfig {
            enabled: true,
            scheme_id: query_schemes::SCHEME_CUSTOM.to_string(),
        });
        assert!(effective_key_script(&key).unwrap().contains("/my-custom"));
    }

    #[test]
    fn the_shipped_metering_and_deepseek_schemes_resolve_for_keys() {
        let provider = provider();
        for scheme_id in [
            query_schemes::SCHEME_OPENCODE_GO_KEY,
            query_schemes::SCHEME_COMMAND_CODE_KEY,
            query_schemes::SCHEME_DEEPSEEK_ACCOUNT,
        ] {
            let script = query_schemes::scheme_script(scheme_id).expect("shipped key script");
            let vars = vars_for(&key("sk-live"), &provider);
            balance_service::resolve(&script, &vars, &ScriptLimits::default())
                .expect("the shipped key script resolves");
        }
    }

    /// An explicitly disabled switch answers "closed" and sends nothing.
    #[tokio::test]
    async fn a_disabled_quota_says_so_instead_of_running() {
        let provider = provider();
        let mut key = key("sk-live");
        key.usage_script =
            Some("({request:{url:'{{baseUrl}}/x'},extractor:()=>({remaining:1})})".to_string());
        key.query_config = Some(query_schemes::QueryConfig {
            enabled: false,
            scheme_id: query_schemes::SCHEME_CUSTOM.to_string(),
        });

        let envelope = refresh_key_usage(&key, &provider)
            .await
            .expect("closed, not failed");
        assert_eq!(envelope["error"], "额度查询已关闭");
        assert!(envelope["usage"].is_null());
    }

    /// Legacy rows kept their implicit state: a script alone is enabled.
    #[tokio::test]
    async fn a_legacy_key_with_only_a_script_still_runs() {
        let _provider = provider();
        let mut key = key("sk-live");
        key.usage_script =
            Some("({request:{url:'{{baseUrl}}/x'},extractor:()=>({remaining:1})})".to_string());
        assert!(key.query_config.is_none());

        let config = query_schemes::effective_query_config(
            key.query_config.as_ref(),
            key.usage_script.as_deref(),
        )
        .expect("legacy intent");
        assert!(config.enabled);
    }

    fn window(id: &str, label: Option<&str>) -> query_script::AccountWindow {
        query_script::AccountWindow {
            id: id.to_string(),
            label: label.map(str::to_string),
            used_percent: Some(30.0),
            resets_at: None,
            status: None,
        }
    }

    /// A window-only answer is a complete answer for a metering key service:
    /// the windows are the quota, so they are kept instead of refused.
    #[test]
    fn a_window_only_answer_is_a_valid_key_answer_that_keeps_its_windows() {
        let usage = query_script::AccountUsage {
            windows: vec![window("rolling_5h", Some("5h"))],
            ..Default::default()
        };

        let finalized = finalize_key_usage(usage).expect("windows are the key's quota");
        assert_eq!(finalized.windows.len(), 1);
        assert_eq!(finalized.windows[0].id, "rolling_5h");
        assert_eq!(finalized.remaining, None);
    }

    /// An amount and its windows belong to the same answer and both survive.
    #[test]
    fn a_real_quota_survives_with_its_windows() {
        let usage = query_script::AccountUsage {
            remaining: Some(12.5),
            unit: Some("credits".to_string()),
            windows: vec![window("weekly", Some("Weekly"))],
            ..Default::default()
        };

        let finalized = finalize_key_usage(usage).expect("quota value kept");
        assert_eq!(finalized.remaining, Some(12.5));
        assert_eq!(finalized.windows.len(), 1);
    }

    /// Nothing reported is still a failure with the same repair message: a
    /// missing answer is never fabricated into a zero.
    #[test]
    fn an_answer_that_reports_nothing_is_a_failure_not_a_zero() {
        let message = finalize_key_usage(query_script::AccountUsage::default())
            .expect_err("no quota reported");
        assert_eq!(message, "查询未返回当前密钥的额度");
    }

    #[test]
    fn an_explicit_invalid_key_answer_preserves_its_invalid_message() {
        let usage = query_script::AccountUsage {
            is_valid: Some(false),
            invalid_message: Some("boom".to_string()),
            ..Default::default()
        };

        let finalized = finalize_key_usage(usage).expect("explicit invalidation is preserved");
        assert_eq!(finalized.is_valid, Some(false));
        assert_eq!(finalized.invalid_message.as_deref(), Some("boom"));

        let env = envelope(finalized);
        assert_eq!(env["isValid"], false);
        assert_eq!(env["invalidMessage"], "boom");
    }

    /// The envelope keeps the windows for the renderer and still parses as the
    /// stored `UsageData` shape (label falls back to the id when missing).
    #[test]
    fn the_envelope_carries_windows_and_parses_as_stored_usage() {
        let usage = query_script::AccountUsage {
            remaining: Some(7.0),
            unit: Some("credits".to_string()),
            windows: vec![window("rolling", Some("5h")), window("weekly", None)],
            ..Default::default()
        };

        let envelope = envelope(usage);
        let stored = &envelope["usage"];
        assert_eq!(stored["windows"][0]["label"], "5h");
        assert_eq!(stored["windows"][1]["label"], "weekly");
        assert!(stored["groups"]
            .as_array()
            .expect("stable shape")
            .is_empty());

        let cached: crate::models::UsageData =
            serde_json::from_value(stored.clone()).expect("the cached usage parses");
        assert_eq!(cached.remaining, Some(7.0));
        assert_eq!(cached.windows.len(), 2);
        assert_eq!(cached.windows[1].label, "weekly");
    }
}
