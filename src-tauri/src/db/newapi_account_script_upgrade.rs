//! One-time upgrade of the shipped `newapi-account` script and cached usage.
//!
//! Previous releases returned `used` and `total: (quota + used) / 500000`
//! alongside `remaining`, causing the UI to render `current / historical_total`
//! for account-level New API balances. Only current balance (`remaining`) is
//! meaningful here, so untouched copies of the shipped script and cached
//! `newapi-account` snapshots are migrated once.

use super::Database;
use crate::shared_runtime::query_schemes::{
    parse_query_config, scheme_script, SCHEME_NEWAPI_ACCOUNT,
};
use serde_json::Value;

const MARKER: &str = "migration.newapi-account.balance-only.v1";

/// The previous shipped `newapi-account` script, frozen verbatim so custom-edited
/// scripts are never overwritten.
const SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT: &str = r#"({
  request: {
    url: "{{baseUrl}}/api/user/self",
    method: "GET",
    headers: {"Authorization": "{{accessToken}}", "New-Api-User": "{{userId}}"}
  },
  extractor: function (response) {
    var data = response.data
    if (!data) {
      return { isValid: false, invalidMessage: "响应中没有 data" }
    }
    var quota = Number(data.quota) || 0
    var used = Number(data.used_quota) || 0
    return { remaining: quota / 500000, used: used / 500000, total: (quota + used) / 500000, unit: "USD" }
  }
})"#;

impl Database {
    pub(super) fn upgrade_newapi_account_scripts(&self) -> Result<(), rusqlite::Error> {
        if self.settings_get_value(MARKER)?.is_some() {
            return Ok(());
        }

        let corrected = scheme_script(SCHEME_NEWAPI_ACCOUNT)
            .expect("newapi-account scheme script must exist");
        let transaction = self.conn.unchecked_transaction()?;

        transaction.execute(
            "UPDATE providers SET wallet_balance_script = ?1 WHERE wallet_balance_script = ?2",
            rusqlite::params![&corrected, SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT],
        )?;
        transaction.execute(
            "UPDATE api_keys SET usage_script = ?1 WHERE usage_script = ?2",
            rusqlite::params![&corrected, SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT],
        )?;

        let rows: Vec<(String, Option<String>, Option<String>, String)> = {
            let mut stmt = transaction.prepare(
                "SELECT id, query_config, usage_script, cached_usage
                 FROM api_keys
                 WHERE cached_usage IS NOT NULL AND TRIM(cached_usage) != ''",
            )?;
            let collected = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })?
                .filter_map(Result::ok)
                .collect();
            collected
        };

        for (id, query_config, usage_script, cached_usage) in rows {
            let is_newapi_account = parse_query_config(query_config.as_deref())
                .map(|c| c.scheme_id == SCHEME_NEWAPI_ACCOUNT)
                .unwrap_or(false)
                || usage_script.as_deref() == Some(corrected.as_str());
            if !is_newapi_account {
                continue;
            }
            let Ok(mut parsed) = serde_json::from_str::<Value>(&cached_usage) else {
                continue;
            };
            let Some(obj) = parsed.as_object_mut() else {
                continue;
            };
            let has_stale_total = obj.get("total").is_some_and(|v| !v.is_null());
            let has_stale_used = obj.get("used").is_some_and(|v| !v.is_null());
            if has_stale_total || has_stale_used {
                obj.insert("total".to_string(), Value::Null);
                obj.insert("used".to_string(), Value::Null);
                if let Ok(updated) = serde_json::to_string(&parsed) {
                    transaction.execute(
                        "UPDATE api_keys SET cached_usage = ?1 WHERE id = ?2",
                        rusqlite::params![updated, id],
                    )?;
                }
            }
        }

        transaction.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, 'true')",
            [MARKER],
        )?;
        transaction.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upgraded_db() -> Database {
        let db = Database::new_in_memory().unwrap();
        db.conn
            .execute("DELETE FROM settings WHERE key = ?1", [MARKER])
            .unwrap();

        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, wallet_balance_script, query_scope)
                 VALUES ('p1', 'AgentRouter', 'https://agentrouter.org', ?1, 'key')",
                [SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, wallet_balance_script, query_scope)
                 VALUES ('p-custom', 'Custom', 'https://custom.example.com', ?1, 'key')",
                [format!("{SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT}\n// mine")],
            )
            .unwrap();

        let account_cfg =
            serde_json::json!({ "enabled": true, "schemeId": SCHEME_NEWAPI_ACCOUNT }).to_string();
        let cached_account = serde_json::json!({
            "remaining": 1270.98093,
            "total": 2325.0,
            "used": 1054.01907,
            "unit": "USD",
            "windows": []
        })
        .to_string();
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, query_config, usage_script, cached_usage)
                 VALUES ('k-acc', 'p1', 'sk-acc', ?1, ?2, ?3)",
                rusqlite::params![account_cfg, SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT, cached_account],
            )
            .unwrap();

        let edited_script = format!("{SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT}\n// mine");
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, query_config, usage_script, cached_usage)
                 VALUES ('k-custom', 'p-custom', 'sk-custom', ?1, ?2, ?3)",
                rusqlite::params![
                    serde_json::json!({ "enabled": true, "schemeId": "custom" }).to_string(),
                    edited_script,
                    cached_account
                ],
            )
            .unwrap();

        let key_cfg =
            serde_json::json!({ "enabled": true, "schemeId": "newapi-key" }).to_string();
        let cached_key = serde_json::json!({
            "remaining": 71.75,
            "total": 100.0,
            "used": 28.25,
            "unit": "USD",
            "windows": []
        })
        .to_string();
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, query_config, usage_script, cached_usage)
                 VALUES ('k-key', 'p1', 'sk-key', ?1, '({request:{url:\"{{baseUrl}}/api/usage/token/\"},extractor:()=>({})})', ?2)",
                rusqlite::params![key_cfg, cached_key],
            )
            .unwrap();

        db.upgrade_newapi_account_scripts().unwrap();
        db
    }

    #[test]
    fn untouched_scripts_and_newapi_account_cache_are_migrated() {
        let db = upgraded_db();
        let corrected = scheme_script(SCHEME_NEWAPI_ACCOUNT).unwrap();

        let provider_script: String = db
            .conn
            .query_row(
                "SELECT wallet_balance_script FROM providers WHERE id = 'p1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(provider_script, corrected);

        let key_script: String = db
            .conn
            .query_row(
                "SELECT usage_script FROM api_keys WHERE id = 'k-acc'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(key_script, corrected);

        let cached_acc: String = db
            .conn
            .query_row(
                "SELECT cached_usage FROM api_keys WHERE id = 'k-acc'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let acc_json: Value = serde_json::from_str(&cached_acc).unwrap();
        assert_eq!(acc_json["remaining"], 1270.98093);
        assert_eq!(acc_json["unit"], "USD");
        assert!(acc_json["total"].is_null());
        assert!(acc_json["used"].is_null());
    }

    #[test]
    fn edited_scripts_and_newapi_key_cache_stay_untouched() {
        let db = upgraded_db();
        let expected_edited = format!("{SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT}\n// mine");

        let provider_script: String = db
            .conn
            .query_row(
                "SELECT wallet_balance_script FROM providers WHERE id = 'p-custom'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(provider_script, expected_edited);

        let custom_key_script: String = db
            .conn
            .query_row(
                "SELECT usage_script FROM api_keys WHERE id = 'k-custom'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(custom_key_script, expected_edited);

        let cached_key: String = db
            .conn
            .query_row(
                "SELECT cached_usage FROM api_keys WHERE id = 'k-key'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let key_json: Value = serde_json::from_str(&cached_key).unwrap();
        assert_eq!(key_json["remaining"], 71.75);
        assert_eq!(key_json["total"], 100.0);
        assert_eq!(key_json["used"], 28.25);
    }

    #[test]
    fn upgrade_runs_only_once() {
        let db = upgraded_db();
        db.conn
            .execute(
                "UPDATE api_keys SET usage_script = ?1 WHERE id = 'k-acc'",
                [SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT],
            )
            .unwrap();

        db.upgrade_newapi_account_scripts().unwrap();

        let key_script: String = db
            .conn
            .query_row(
                "SELECT usage_script FROM api_keys WHERE id = 'k-acc'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(key_script, SUPERSEDED_NEWAPI_ACCOUNT_SCRIPT);
    }
}
