//! One-time migration moving all remaining provider-level quota queries and
//! account credentials onto API keys.
//!
//! Previously, `providers` held `token`, `wallet_balance_user_id`,
//! `wallet_balance_script`, `query_config`, and cached account balances while
//! OpenCode / Command Code lived on `api_keys`. This migration unifies every
//! quota query on `api_keys`:
//! - Moves provider `token` / `wallet_balance_user_id` into `access_token` /
//!   `account_user_id` on the provider's best target key;
//! - Moves provider `query_config` / `wallet_balance_script` / cached usage
//!   onto that key if the key has not configured its own query yet;
//! - Backfills `custom_usage_script` for existing custom key scripts so
//!   switching schemes never overwrites them;
//! - Sets `providers.query_scope = 'key'` and clears provider-level balance
//!   fields while keeping SQL columns intact for safe rollback.

use super::Database;
use crate::models::UsageData;
use crate::shared_runtime::query_schemes::{
    effective_query_config, parse_query_config, serialize_query_config, SCHEME_CUSTOM,
};
use rusqlite::OptionalExtension;

const MARKER: &str = "migration.quota-all-key-level.v1";

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

struct LegacyProviderRow {
    id: String,
    token: Option<String>,
    wallet_balance_user_id: Option<String>,
    wallet_balance_script: Option<String>,
    query_config_raw: Option<String>,
    cached_usage_raw: Option<String>,
    cached_wallet_balance: Option<f64>,
    cached_wallet_balance_currency: Option<String>,
    last_balance_checked_at: Option<String>,
    last_usage_checked_at: Option<String>,
}

struct CandidateKeyRow {
    id: String,
    is_active: bool,
    is_exhausted: bool,
    usage_script: Option<String>,
    query_config_raw: Option<String>,
    access_token: Option<String>,
    account_user_id: Option<String>,
    custom_usage_script: Option<String>,
    cached_usage_raw: Option<String>,
}

impl Database {
    pub(super) fn upgrade_quota_all_key_level(&self) -> Result<(), rusqlite::Error> {
        if self.settings_get_value(MARKER)?.is_some() {
            return Ok(());
        }

        let transaction = self.conn.unchecked_transaction()?;

        // 1. Backfill custom_usage_script for any existing keys running a custom script
        // so switching to a built-in scheme afterwards will preserve their custom script.
        {
            let mut stmt = transaction.prepare(
                "SELECT id, usage_script, query_config FROM api_keys
                 WHERE COALESCE(TRIM(usage_script), '') <> ''
                   AND COALESCE(TRIM(custom_usage_script), '') = ''",
            )?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            for (key_id, script, raw_config) in rows {
                let parsed = parse_query_config(raw_config.as_deref());
                let eff = effective_query_config(parsed.as_ref(), Some(&script));
                if eff
                    .as_ref()
                    .is_some_and(|cfg| cfg.scheme_id == SCHEME_CUSTOM)
                {
                    transaction.execute(
                        "UPDATE api_keys SET custom_usage_script = ?1 WHERE id = ?2",
                        rusqlite::params![script.trim(), key_id],
                    )?;
                }
            }
        }

        // 2. Migrate provider-level credentials, query scripts, and cached balances.
        let providers = {
            let mut stmt = transaction.prepare(
                "SELECT id, token, wallet_balance_user_id, wallet_balance_script, query_config,
                        cached_usage, cached_wallet_balance, cached_wallet_balance_currency,
                        last_balance_checked_at, last_usage_checked_at
                 FROM providers",
            )?;
            let collected = stmt
                .query_map([], |row| {
                    Ok(LegacyProviderRow {
                        id: row.get(0)?,
                        token: non_empty(row.get::<_, Option<String>>(1)?.as_deref()),
                        wallet_balance_user_id: non_empty(
                            row.get::<_, Option<String>>(2)?.as_deref(),
                        ),
                        wallet_balance_script: non_empty(
                            row.get::<_, Option<String>>(3)?.as_deref(),
                        ),
                        query_config_raw: non_empty(row.get::<_, Option<String>>(4)?.as_deref()),
                        cached_usage_raw: non_empty(row.get::<_, Option<String>>(5)?.as_deref()),
                        cached_wallet_balance: row.get(6)?,
                        cached_wallet_balance_currency: non_empty(
                            row.get::<_, Option<String>>(7)?.as_deref(),
                        ),
                        last_balance_checked_at: non_empty(
                            row.get::<_, Option<String>>(8)?.as_deref(),
                        ),
                        last_usage_checked_at: non_empty(
                            row.get::<_, Option<String>>(9)?.as_deref(),
                        ),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            collected
        };

        for provider in providers {
            let has_provider_query = provider.wallet_balance_script.is_some()
                || provider.query_config_raw.is_some()
                || provider.token.is_some()
                || provider.wallet_balance_user_id.is_some();
            if !has_provider_query {
                continue;
            }

            let keys = {
                let mut stmt = transaction.prepare(
                    "SELECT id, is_active, is_exhausted, usage_script, query_config,
                            access_token, account_user_id, custom_usage_script, cached_usage
                     FROM api_keys
                     WHERE provider_id = ?1
                     ORDER BY is_active DESC, is_exhausted ASC, priority ASC",
                )?;
                let collected = stmt
                    .query_map([&provider.id], |row| {
                        Ok(CandidateKeyRow {
                            id: row.get(0)?,
                            is_active: row.get::<_, i32>(1)? != 0,
                            is_exhausted: row.get::<_, i32>(2)? != 0,
                            usage_script: non_empty(row.get::<_, Option<String>>(3)?.as_deref()),
                            query_config_raw: non_empty(
                                row.get::<_, Option<String>>(4)?.as_deref(),
                            ),
                            access_token: non_empty(row.get::<_, Option<String>>(5)?.as_deref()),
                            account_user_id: non_empty(row.get::<_, Option<String>>(6)?.as_deref()),
                            custom_usage_script: non_empty(
                                row.get::<_, Option<String>>(7)?.as_deref(),
                            ),
                            cached_usage_raw: non_empty(
                                row.get::<_, Option<String>>(8)?.as_deref(),
                            ),
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                collected
            };

            let target = keys
                .iter()
                .find(|k| {
                    k.is_active
                        && !k.is_exhausted
                        && k.query_config_raw.is_none()
                        && k.usage_script.is_none()
                })
                .or_else(|| {
                    keys.iter()
                        .find(|k| k.query_config_raw.is_none() && k.usage_script.is_none())
                })
                .or_else(|| keys.iter().find(|k| k.is_active && !k.is_exhausted))
                .or_else(|| keys.first());

            if let Some(target) = target {
                let next_access_token = target.access_token.clone().or(provider.token.clone());
                let next_user_id = target
                    .account_user_id
                    .clone()
                    .or(provider.wallet_balance_user_id.clone());
                transaction.execute(
                    "UPDATE api_keys SET access_token = ?1, account_user_id = ?2 WHERE id = ?3",
                    rusqlite::params![next_access_token, next_user_id, target.id],
                )?;

                if target.query_config_raw.is_none()
                    && target.usage_script.is_none()
                    && (provider.wallet_balance_script.is_some()
                        || provider.query_config_raw.is_some())
                {
                    let parsed_cfg = parse_query_config(provider.query_config_raw.as_deref());
                    let eff_cfg = effective_query_config(
                        parsed_cfg.as_ref(),
                        provider.wallet_balance_script.as_deref(),
                    );
                    let cfg_json = eff_cfg.as_ref().and_then(serialize_query_config);
                    let custom_script = if target.custom_usage_script.is_some() {
                        target.custom_usage_script.clone()
                    } else if eff_cfg
                        .as_ref()
                        .is_some_and(|cfg| cfg.scheme_id == SCHEME_CUSTOM)
                    {
                        provider.wallet_balance_script.clone()
                    } else {
                        None
                    };

                    let migrated_usage = if target.cached_usage_raw.is_none() {
                        provider.cached_usage_raw.clone().or_else(|| {
                            provider.cached_wallet_balance.map(|balance| {
                                let usage = UsageData {
                                    total: None,
                                    used: None,
                                    remaining: Some(balance),
                                    unit: provider.cached_wallet_balance_currency.clone(),
                                    is_unlimited: None,
                                    expire_at: None,
                                    windows: Vec::new(),
                                    groups: Vec::new(),
                                };
                                serde_json::to_string(&usage).unwrap_or_default()
                            })
                        })
                    } else {
                        target.cached_usage_raw.clone()
                    };
                    let migrated_checked_at = if target.cached_usage_raw.is_none() {
                        provider
                            .last_usage_checked_at
                            .clone()
                            .or(provider.last_balance_checked_at.clone())
                    } else {
                        None
                    };

                    if migrated_checked_at.is_some() {
                        transaction.execute(
                            "UPDATE api_keys SET usage_script = ?1, query_config = ?2,
                                    custom_usage_script = ?3, cached_usage = COALESCE(cached_usage, ?4),
                                    last_usage_checked_at = COALESCE(last_usage_checked_at, ?5)
                             WHERE id = ?6",
                            rusqlite::params![
                                provider.wallet_balance_script,
                                cfg_json,
                                custom_script,
                                migrated_usage,
                                migrated_checked_at,
                                target.id,
                            ],
                        )?;
                    } else {
                        transaction.execute(
                            "UPDATE api_keys SET usage_script = ?1, query_config = ?2,
                                    custom_usage_script = ?3, cached_usage = COALESCE(cached_usage, ?4)
                             WHERE id = ?5",
                            rusqlite::params![
                                provider.wallet_balance_script,
                                cfg_json,
                                custom_script,
                                migrated_usage,
                                target.id,
                            ],
                        )?;
                    }
                }
            }
        }

        // 3. Unify all providers to key scope and clear provider-level balance columns.
        transaction.execute(
            "UPDATE providers SET
                query_scope = 'key',
                token = NULL,
                token_secret_ref = NULL,
                wallet_balance_user_id = NULL,
                wallet_balance_script = NULL,
                query_config = NULL,
                cached_wallet_balance = NULL,
                cached_wallet_balance_currency = NULL,
                last_balance_checked_at = NULL,
                cached_usage = NULL,
                last_usage_checked_at = NULL,
                wallet_balance_type = 'none',
                wallet_balance_url = NULL,
                wallet_balance_path = NULL,
                wallet_balance_headers = NULL",
            [],
        )?;

        transaction.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, 'true')",
            [MARKER],
        )?;
        transaction.commit()
    }

    pub fn quota_all_key_migration_completed(&self) -> Result<bool, rusqlite::Error> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [MARKER],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map(|v| v.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_runtime::query_schemes::{
        scheme_script, SCHEME_CUSTOM, SCHEME_NEWAPI_ACCOUNT,
    };

    fn reset_marker(db: &Database) {
        db.conn
            .execute("DELETE FROM settings WHERE key = ?1", [MARKER])
            .unwrap();
    }

    #[test]
    fn migrates_newapi_provider_credentials_script_and_balance_to_key() {
        let db = Database::new_in_memory().unwrap();
        reset_marker(&db);

        let script = scheme_script(SCHEME_NEWAPI_ACCOUNT).expect("newapi account script");
        let cfg =
            serde_json::json!({ "enabled": true, "schemeId": SCHEME_NEWAPI_ACCOUNT }).to_string();
        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, token, wallet_balance_user_id,
                    wallet_balance_script, query_config, cached_wallet_balance,
                    cached_wallet_balance_currency, last_balance_checked_at, query_scope)
                 VALUES ('p1', 'AgentRouter', 'https://agentrouter.org', 'acc-tok-1', '10086',
                    ?1, ?2, 42.5, 'USD', '2026-12-01T00:00:00Z', 'account')",
                rusqlite::params![script, cfg],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, alias, value, priority, is_active, is_exhausted)
                 VALUES ('k1', 'p1', 'Main', 'sk-main', 0, 1, 0)",
                [],
            )
            .unwrap();

        db.upgrade_quota_all_key_level().unwrap();

        let provider = db.provider_get("p1").unwrap().unwrap();
        assert_eq!(provider.query_scope, "key");
        assert!(provider.token.is_none());
        assert!(provider.wallet_balance_user_id.is_none());
        assert!(provider.wallet_balance_script.is_none());
        assert!(provider.query_config.is_none());
        assert!(provider.cached_wallet_balance.is_none());

        let key = db.api_key_get("k1").unwrap().unwrap();
        assert_eq!(key.access_token.as_deref(), Some("acc-tok-1"));
        assert_eq!(key.account_user_id.as_deref(), Some("10086"));
        assert_eq!(
            key.query_config
                .as_ref()
                .map(|c| (c.enabled, c.scheme_id.as_str())),
            Some((true, SCHEME_NEWAPI_ACCOUNT))
        );
        assert_eq!(
            key.cached_usage.as_ref().and_then(|u| u.remaining),
            Some(42.5)
        );
        assert_eq!(
            key.cached_usage.as_ref().and_then(|u| u.unit.as_deref()),
            Some("USD")
        );
    }

    #[test]
    fn prefers_active_key_without_existing_query_and_preserves_custom_script() {
        let db = Database::new_in_memory().unwrap();
        reset_marker(&db);

        let custom = "({request:{url:'{{baseUrl}}/custom'},extractor:()=>({remaining:5})})";
        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, token, wallet_balance_user_id,
                    wallet_balance_script, query_scope)
                 VALUES ('p1', 'Relay', 'https://relay.example.com', 'tok-p', '999', ?1, 'account')",
                [custom],
            )
            .unwrap();
        // k1 already has its own query_config; k2 is unconfigured and active.
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, priority, is_active, is_exhausted, usage_script, query_config)
                 VALUES ('k1', 'p1', 'sk-1', 0, 1, 0, '({request:{url:\"{{baseUrl}}/x\"},extractor:()=>({})})', '{\"enabled\":true,\"schemeId\":\"custom\"}')",
                [],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, priority, is_active, is_exhausted)
                 VALUES ('k2', 'p1', 'sk-2', 1, 1, 0)",
                [],
            )
            .unwrap();

        db.upgrade_quota_all_key_level().unwrap();

        let k1 = db.api_key_get("k1").unwrap().unwrap();
        assert_eq!(
            k1.custom_usage_script.as_deref(),
            Some("({request:{url:\"{{baseUrl}}/x\"},extractor:()=>({})})")
        );
        assert!(k1.access_token.is_none());

        let k2 = db.api_key_get("k2").unwrap().unwrap();
        assert_eq!(k2.access_token.as_deref(), Some("tok-p"));
        assert_eq!(k2.account_user_id.as_deref(), Some("999"));
        assert_eq!(k2.custom_usage_script.as_deref(), Some(custom));
        assert_eq!(
            k2.query_config.as_ref().map(|c| c.scheme_id.as_str()),
            Some(SCHEME_CUSTOM)
        );
    }

    #[test]
    fn migration_is_idempotent() {
        let db = Database::new_in_memory().unwrap();
        assert!(db.quota_all_key_migration_completed().unwrap());

        // Inserting a provider after the marker ran must not be wiped on a subsequent call.
        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, token, query_scope)
                 VALUES ('p2', 'Later', 'https://later.example.com', 'keep-if-manual', 'key')",
                [],
            )
            .unwrap();
        db.upgrade_quota_all_key_level().unwrap();
        let p2 = db.provider_get("p2").unwrap().unwrap();
        assert_eq!(p2.token.as_deref(), Some("keep-if-manual"));
    }
}
