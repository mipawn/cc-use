/// Shared macro for building dynamic UPDATE queries.
/// Pushes `"$col = ?"` into `$sets` and boxes the value into `$params`
/// when the Option field is Some.
macro_rules! add_field {
    ($field:expr, $col:expr, $sets:expr, $params:expr) => {
        if let Some(ref val) = $field {
            $sets.push(format!("{} = ?", $col));
            $params.push(Box::new(val.clone()));
        }
    };
}

pub mod antigravity_usage;
pub mod api_keys;
mod client_profile_migration;
pub mod client_profiles;
mod command_code_script_upgrade;
pub mod gateway_metrics;
mod go_preset_cleanup;
mod keychain_migration;
pub mod managed_instances;
mod model_config_cleanup;
mod newapi_account_script_upgrade;
pub mod projects;
pub mod provider_model_catalogs;
pub mod providers;
pub mod proxy_sessions;
mod quota_all_key_upgrade;
mod quota_scope_upgrade;
pub mod request_logs;
pub mod settings;
pub mod usage_logs;
pub mod user_agents;

use rusqlite::Connection;
use std::path::PathBuf;

use keychain_migration::{LegacySecretReadError, LegacySecretReader, SystemKeychainReader};

/// One-shot marker for the v3.25.0 Antigravity failure-signal backfill.
const ANTIGRAVITY_FAILURE_SIGNAL_MARKER: &str = "migration.antigravityFailureSignal.v1";

/// Convert a stored-config problem into a SQLite error whose Display never
/// repeats the stored JSON (it can contain user-typed configuration).
fn connection_config_error(message: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message,
        )),
    )
}

/// Build the gateway connection snapshot for one legacy row from the bound
/// key's Claude Code client configuration. Only explicit non-empty Base URL,
/// Claude Code User-Agent and a valid explicit auth scheme are copied; model
/// mappings, roles, query preferences and startup settings are not.
fn snapshot_legacy_gateway_config(
    client_configs: Option<&str>,
) -> Result<crate::models::GatewayConnectionConfig, rusqlite::Error> {
    let mut config = crate::models::GatewayConnectionConfig {
        auth_scheme: "bearer".to_string(),
        ..Default::default()
    };
    let Some(raw) = client_configs.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(config);
    };
    let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|_| {
        connection_config_error(
            "The bound API key's stored client configuration is invalid".to_string(),
        )
    })?;
    let Some(claude_code) = parsed.get("claude_code") else {
        return Ok(config);
    };
    let Some(claude_code) = claude_code.as_object() else {
        return Ok(config);
    };
    config.base_url = claude_code
        .get("baseUrl")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    config.user_agent = claude_code
        .get("proxyUserAgent")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if let Some(scheme) = claude_code
        .get("authScheme")
        .and_then(|value| value.as_str())
        .and_then(|value| {
            crate::shared_runtime::gateway_connection::GatewayAuthScheme::parse(value)
        })
    {
        config.auth_scheme = scheme.as_str().to_string();
    }
    Ok(config)
}

pub struct Database {
    pub conn: Connection,
}

impl Database {
    pub fn new() -> Result<Self, rusqlite::Error> {
        let db_path = Self::get_db_path();

        // Ensure parent directory exists
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }

        let conn = Connection::open(&db_path)?;
        conn.execute_batch("PRAGMA journal_mode = WAL;")?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;

        let db = Self { conn };
        db.run_migrations(Some(&SystemKeychainReader))?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn new_in_memory() -> Result<Self, rusqlite::Error> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self { conn };
        db.run_migrations(None)?;
        Ok(db)
    }

    fn get_db_path() -> PathBuf {
        let base = app_data_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("data").join("cc-use.db")
    }

    /// Get the path to the old Electron version's DB file.
    pub fn get_electron_db_path() -> PathBuf {
        let electron_dir_name = "cc-use";
        #[cfg(target_os = "macos")]
        let base = dirs::data_dir().map(|p| p.join(electron_dir_name));
        #[cfg(not(target_os = "macos"))]
        let base: Option<PathBuf> = None;

        base.unwrap_or_else(|| PathBuf::from("."))
            .join("data")
            .join("cc-use.db")
    }

    fn run_migrations(
        &self,
        legacy_secret_reader: Option<&dyn LegacySecretReader>,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS providers (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                base_url TEXT NOT NULL,
                http_proxy TEXT,
                website TEXT,
                remark TEXT,
                token TEXT,
                token_secret_ref TEXT,
                icon TEXT,
                wallet_balance_type TEXT DEFAULT 'none',
                wallet_balance_url TEXT,
                wallet_balance_path TEXT,
                wallet_balance_headers TEXT,
                wallet_balance_user_id TEXT,
                cached_wallet_balance REAL,
                -- v3.10.0: the currency the balance was quoted in, so a CNY
                -- balance is never rendered with a dollar sign.
                cached_wallet_balance_currency TEXT,
                last_balance_checked_at TEXT,
                usage_type TEXT DEFAULT 'none',
                usage_url TEXT,
                usage_path TEXT,
                usage_headers TEXT,
                cached_usage TEXT,
                last_usage_checked_at TEXT,
                -- v3.10.0: which template this account started from, and the
                -- full configuration a new key for it inherits.
                preset_id TEXT NOT NULL DEFAULT 'custom',
                -- v3.19.0: which scope the quota is asked in — `account` for a
                -- provider-level query, `key` when each API key carries its own.
                query_scope TEXT NOT NULL DEFAULT 'account',
                default_key_config TEXT,
                -- v3.11.0: the account query — request and reader in one
                -- editable script. Empty means no account query configured.
                wallet_balance_script TEXT,
                -- v3.18.0: the account query switch and catalogue scheme, as
                -- a serialised QueryConfig. NULL means a row saved before a
                -- per-scheme switch existed (script presence was the intent).
                query_config TEXT,
                -- v3.12.0: extra headers this provider's traffic carries.
                request_headers TEXT,
                -- v3.10.0: request-shaping adapter. Saved config, not a label
                -- derived from the preset.
                request_adapter TEXT NOT NULL DEFAULT 'none',
                -- v3.21.0: gateway `/responses` rectification for this
                -- provider; off unless the user explicitly enables it.
                responses_rectifier INTEGER NOT NULL DEFAULT 0,
                is_active INTEGER DEFAULT 1,
                sort_order INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS provider_model_catalogs (
                provider_id TEXT PRIMARY KEY REFERENCES providers(id) ON DELETE CASCADE,
                models_json TEXT NOT NULL,
                revision INTEGER NOT NULL,
                updated_at TEXT NOT NULL,
                query_config_json TEXT
            );

            CREATE TABLE IF NOT EXISTS api_keys (
                id TEXT PRIMARY KEY,
                provider_id TEXT REFERENCES providers(id) ON DELETE CASCADE,
                alias TEXT,
                value TEXT NOT NULL,
                secret_ref TEXT,
                types TEXT DEFAULT '[\"claude_code\"]',
                priority INTEGER DEFAULT 0,
                is_exhausted INTEGER DEFAULT 0,
                is_active INTEGER DEFAULT 1,
                config TEXT,
                usage_type TEXT DEFAULT 'none',
                usage_url TEXT,
                usage_path TEXT,
                usage_headers TEXT,
                cached_usage TEXT,
                last_usage_checked_at TEXT,
                -- v3.11.0: this key's own quota query.
                usage_script TEXT,
                -- v3.18.0: the quota query switch and catalogue scheme.
                query_config TEXT,
                access_token TEXT,
                account_user_id TEXT,
                custom_usage_script TEXT,
                client_configs TEXT
            );

            CREATE TABLE IF NOT EXISTS projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                path TEXT NOT NULL UNIQUE,
                group_name TEXT,
                remark TEXT,
                provider_id TEXT REFERENCES providers(id) ON DELETE SET NULL,
                api_key_id TEXT REFERENCES api_keys(id) ON DELETE SET NULL,
                cli_type TEXT DEFAULT 'claude_code',
                terminal_type TEXT DEFAULT 'iterm2',
                prelaunch_command TEXT,
                last_opened_at TEXT
            );

            CREATE TABLE IF NOT EXISTS project_client_bindings (
                project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
                cli_type TEXT NOT NULL,
                provider_id TEXT REFERENCES providers(id) ON DELETE SET NULL,
                api_key_id TEXT REFERENCES api_keys(id) ON DELETE SET NULL,
                client_profile_id TEXT,
                terminal_type TEXT NOT NULL DEFAULT 'iterm2',
                prelaunch_command TEXT,
                PRIMARY KEY (project_id, cli_type)
            );

            CREATE INDEX IF NOT EXISTS idx_project_client_bindings_cli
            ON project_client_bindings(cli_type, project_id);

            CREATE TABLE IF NOT EXISTS custom_user_agents (
                value TEXT PRIMARY KEY NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT
            );

            CREATE TABLE IF NOT EXISTS usage_logs (
                id TEXT PRIMARY KEY,
                project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
                project_name TEXT NOT NULL,
                provider_id TEXT REFERENCES providers(id) ON DELETE SET NULL,
                provider_name TEXT,
                api_key_id TEXT REFERENCES api_keys(id) ON DELETE SET NULL,
                api_key_alias TEXT,
                key_type TEXT,
                launched_at TEXT NOT NULL,
                duration INTEGER
            );

            CREATE TABLE IF NOT EXISTS request_logs (
                id TEXT PRIMARY KEY,
                provider_id TEXT REFERENCES providers(id) ON DELETE SET NULL,
                api_key_id TEXT REFERENCES api_keys(id) ON DELETE SET NULL,
                project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
                session_id TEXT,
                model TEXT,
                request_model TEXT,
                upstream_request_model TEXT,
                response_model TEXT,
                request_kind TEXT,
                request_id TEXT,
                input_tokens INTEGER DEFAULT 0,
                output_tokens INTEGER DEFAULT 0,
                cache_read_tokens INTEGER DEFAULT 0,
                cache_creation_tokens INTEGER DEFAULT 0,
                latency_ms INTEGER,
                first_token_ms INTEGER,
                last_token_ms INTEGER,
                status_code INTEGER,
                error_message TEXT,
                outcome TEXT,
                is_streaming INTEGER DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS proxy_sessions (
                session_token TEXT PRIMARY KEY,
                provider_id TEXT NOT NULL,
                api_key_id TEXT NOT NULL,
                client_profile_id TEXT,
                project_id TEXT,
                created_at TEXT NOT NULL,
                cli_type TEXT,
                session_kind TEXT NOT NULL DEFAULT 'managed',
                last_seen_at TEXT NOT NULL,
                expires_at TEXT,
                revoked_at TEXT,
                revoked_reason TEXT,
                -- v3.15.0: gateway outlets reuse this table; only gateway rows
                -- use display_name and is_active.
                display_name TEXT,
                is_active INTEGER NOT NULL DEFAULT 1,
                -- v3.16.0: gateway-only JSON connection overrides.
                gateway_connection_config TEXT,
                gateway_model_policy TEXT
            );

            CREATE TABLE IF NOT EXISTS client_profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                client_kind TEXT NOT NULL,
                provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
                api_key_id TEXT NOT NULL REFERENCES api_keys(id) ON DELETE CASCADE,
                model_config TEXT,
                connection_config TEXT,
                launch_env TEXT,
                is_default INTEGER NOT NULL DEFAULT 0,
                sort_order INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_client_profiles_kind
            ON client_profiles(client_kind, sort_order);

            CREATE INDEX IF NOT EXISTS idx_client_profiles_key
            ON client_profiles(api_key_id);

            CREATE TABLE IF NOT EXISTS gateway_request_events (
                id TEXT PRIMARY KEY,
                created_at TEXT NOT NULL,
                kind TEXT NOT NULL,
                method TEXT NOT NULL,
                path TEXT NOT NULL,
                status_code INTEGER,
                latency_ms INTEGER,
                provider_name TEXT,
                key_alias TEXT,
                is_streaming INTEGER DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_gateway_request_events_created
            ON gateway_request_events(created_at DESC);

            CREATE TABLE IF NOT EXISTS managed_instances (
                id TEXT PRIMARY KEY,
                session_token TEXT NOT NULL UNIQUE REFERENCES proxy_sessions(session_token) ON DELETE CASCADE,
                project_id TEXT REFERENCES projects(id) ON DELETE SET NULL,
                provider_id TEXT REFERENCES providers(id) ON DELETE SET NULL,
                api_key_id TEXT REFERENCES api_keys(id) ON DELETE SET NULL,
                client_profile_id TEXT,
                cli_type TEXT NOT NULL,
                terminal_type TEXT NOT NULL,
                project_path TEXT NOT NULL,
                shell_pid INTEGER,
                process_pid INTEGER,
                status TEXT NOT NULL DEFAULT 'launching',
                assignment_source TEXT,
                last_seen_at TEXT NOT NULL,
                launched_at TEXT NOT NULL,
                stopped_at TEXT,
                stop_reason TEXT,
                exit_code INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_managed_instances_status_seen
            ON managed_instances(status, last_seen_at DESC);

            CREATE TABLE IF NOT EXISTS antigravity_sync_files (
                file_path TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                conversation_id TEXT NOT NULL,
                db_size INTEGER NOT NULL,
                db_mtime_ns INTEGER NOT NULL,
                wal_size INTEGER NOT NULL DEFAULT 0,
                wal_mtime_ns INTEGER NOT NULL DEFAULT 0,
                synced_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS antigravity_usage_events (
                id TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                conversation_id TEXT NOT NULL,
                gen_idx INTEGER NOT NULL,
                response_key TEXT NOT NULL,
                model TEXT,
                project_name TEXT,
                conversation_title TEXT,
                input_tokens INTEGER NOT NULL DEFAULT 0,
                output_tokens INTEGER NOT NULL DEFAULT 0,
                thinking_tokens INTEGER,
                response_tokens INTEGER,
                cache_read_tokens INTEGER NOT NULL DEFAULT 0,
                cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
                ttft_ms INTEGER,
                generation_ms INTEGER,
                total_ms INTEGER,
                retry_count INTEGER NOT NULL DEFAULT 0,
                failed INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                UNIQUE(source, conversation_id, response_key)
            );

            CREATE INDEX IF NOT EXISTS idx_antigravity_usage_created
            ON antigravity_usage_events(created_at DESC);

            CREATE INDEX IF NOT EXISTS idx_antigravity_usage_source_created
            ON antigravity_usage_events(source, created_at DESC);

            CREATE INDEX IF NOT EXISTS idx_antigravity_usage_source_conv
            ON antigravity_usage_events(source, conversation_id);

",
        )?;

        // v3.7.0: `discovered_sessions` belonged to the V1 PID-observation model,
        // which V2 replaced with explicit launch-time identity. Nothing has read
        // or written it since; see docs/v3.7.0/cleanup-legacy.md.
        self.conn
            .execute_batch("DROP TABLE IF EXISTS discovered_sessions;")?;

        // Run ALTER TABLE migrations for backward compatibility with existing databases
        self.run_alter_migrations();
        // Snapshot the old implicit Claude Code connection exactly once, after
        // the column exists and before anything can read a gateway row.
        self.migrate_gateway_connection_config()?;
        self.clear_shipped_go_model_defaults()?;
        self.clear_retired_model_overrides()?;
        // The shipped Command Code template read windowLimits from the wrong
        // nesting; rescue untouched copies of it once.
        self.upgrade_command_code_scripts()?;
        // OpenCode Go and Command Code moved their quota to the key scope: mark
        // the providers that used the old account query and clear its columns.
        self.upgrade_quota_scope()?;
        // Unify all quota queries at the key level: migrate any remaining
        // provider-level account query credentials/scripts onto a key once.
        self.upgrade_quota_all_key_level()?;
        self.upgrade_newapi_account_scripts()?;
        self.migrate_legacy_keys_to_client_profiles()?;
        // v3.25.0: the Antigravity failure signal only exists in rows written
        // after the columns above. Nothing else would force a re-read, because
        // an unchanged conversation database keeps its stored fingerprint.
        self.reset_antigravity_index_once()?;
        self.restore_legacy_keychain_secrets(legacy_secret_reader)?;

        Ok(())
    }

    /// Drops the Antigravity index bookkeeping exactly once after the failure
    /// columns are added, so the next reconciliation pass re-reads every
    /// conversation and backfills `failed` / `retry_count`.
    ///
    /// Only `antigravity_sync_files` is cleared: indexed events stay, and each
    /// conversation is replaced atomically when it is re-read. Removing the
    /// pointers is what makes an otherwise unchanged conversation look stale.
    fn reset_antigravity_index_once(&self) -> Result<(), rusqlite::Error> {
        const MARKER: &str = ANTIGRAVITY_FAILURE_SIGNAL_MARKER;
        if self.settings_get_value(MARKER)?.is_some() {
            return Ok(());
        }
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute("DELETE FROM antigravity_sync_files", [])?;
        transaction.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            rusqlite::params![MARKER, "1"],
        )?;
        transaction.commit()
    }

    /// Open a Database from a specific file path (used for migration).
    pub fn open_at(path: &std::path::Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode = WAL;")?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self { conn };
        db.run_migrations(None)?;
        Ok(db)
    }

    /// Check if the database is empty (no providers).
    pub fn is_empty(&self) -> bool {
        self.conn
            .query_row("SELECT COUNT(*) FROM providers", [], |row| {
                row.get::<_, i32>(0)
            })
            .unwrap_or(0)
            == 0
    }

    /// Get row counts for migration statistics.
    pub fn get_migration_stats(&self) -> (i32, i32, i32, i32, i32) {
        let count = |table: &str| -> i32 {
            self.conn
                .query_row(&format!("SELECT COUNT(*) FROM {}", table), [], |row| {
                    row.get(0)
                })
                .unwrap_or(0)
        };
        (
            count("providers"),
            count("api_keys"),
            count("projects"),
            count("request_logs"),
            count("usage_logs"),
        )
    }

    pub fn time_range_where(&self, col: &str, time_range: &str) -> String {
        let local_date = Self::local_date_expr(col);
        match time_range {
            "today" => format!("WHERE {} = DATE('now', 'localtime')", local_date),
            "yesterday" => format!("WHERE {} = DATE('now', 'localtime', '-1 day')", local_date),
            "week" => format!(
                "WHERE {} >= DATE('now', 'localtime', '-6 days')",
                local_date
            ),
            "last30Days" => format!(
                "WHERE {} >= DATE('now', 'localtime', '-29 days')",
                local_date
            ),
            "lastYear" => format!(
                "WHERE {} >= DATE('now', 'localtime', '-364 days')",
                local_date
            ),
            "month" => format!(
                "WHERE {} >= DATE('now', 'localtime', 'start of month')",
                local_date
            ),
            "lastMonth" => format!(
                "WHERE {} >= DATE('now', 'localtime', 'start of month', '-1 month') AND {} < DATE('now', 'localtime', 'start of month')",
                local_date, local_date
            ),
            "year" => format!(
                "WHERE {} >= DATE('now', 'localtime', 'start of year')",
                local_date
            ),
            custom if custom.starts_with("custom:") => {
                let mut parts = custom.split(':');
                let _ = parts.next();
                let start = parts.next();
                let end = parts.next();
                let no_more = parts.next().is_none();
                match (start, end, no_more) {
                    (Some(start), Some(end), true)
                        if chrono::NaiveDate::parse_from_str(start, "%Y-%m-%d").is_ok()
                            && chrono::NaiveDate::parse_from_str(end, "%Y-%m-%d").is_ok()
                            && start <= end =>
                    {
                        format!(
                            "WHERE {} >= DATE('{}') AND {} <= DATE('{}')",
                            local_date, start, local_date, end
                        )
                    }
                    _ => "WHERE 1 = 0".to_string(),
                }
            }
            _ => String::new(), // "all"
        }
    }

    pub fn local_date_expr(col: &str) -> String {
        format!("DATE({}, 'localtime')", col)
    }

    /// Write every pre-script account query out as the script it meant.
    ///
    /// Providers and keys created before v3.11.0 kept a query as a kind plus an
    /// address, and the running code no longer speaks that vocabulary. Doing
    /// this here rather than on first edit means an existing balance keeps
    /// answering instead of going dark until someone retypes it.
    fn lift_queries_onto_scripts(&self) {
        use crate::shared_runtime::account_scripts;

        // A provider's account query: the balance kind if it had one, else the
        // usage kind, because both answered the same question.
        let mut statement = match self.conn.prepare(
            "SELECT id, wallet_balance_type, wallet_balance_url, wallet_balance_headers,
                    wallet_balance_path, usage_type, usage_url, usage_headers, usage_path
             FROM providers
             WHERE wallet_balance_script IS NULL",
        ) {
            Ok(statement) => statement,
            Err(_) => return,
        };

        let rows: Vec<(
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = match statement.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
            ))
        }) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(_) => return,
        };
        drop(statement);

        for (
            id,
            balance_kind,
            balance_url,
            balance_headers,
            balance_path,
            usage_kind,
            usage_url,
            usage_headers,
            usage_path,
        ) in rows
        {
            let lifted = account_scripts::lift_from_legacy(
                &balance_kind,
                balance_url.as_deref(),
                balance_headers.as_deref(),
                balance_path.as_deref(),
            )
            .or_else(|| {
                let script = account_scripts::usage_for_legacy_kind(usage_kind.trim())?;
                account_scripts::lift_from_legacy(
                    usage_kind.trim(),
                    usage_url.as_deref().or(Some(script.url)),
                    usage_headers.as_deref(),
                    usage_path.as_deref(),
                )
            });

            let Some(script) = lifted else { continue };
            let _ = self.conn.execute(
                "UPDATE providers SET wallet_balance_script = ?1 WHERE id = ?2",
                rusqlite::params![script, id],
            );
        }

        let mut statement = match self.conn.prepare(
            "SELECT id, usage_type, usage_url, usage_headers, usage_path
             FROM api_keys
             WHERE usage_script IS NULL",
        ) {
            Ok(statement) => statement,
            Err(_) => return,
        };

        let rows: Vec<(
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = match statement.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        }) {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(_) => return,
        };
        drop(statement);

        for (id, kind, url, headers, path) in rows {
            let Some(script) = account_scripts::lift_key_usage_from_legacy(
                kind.trim(),
                url.as_deref(),
                headers.as_deref(),
                path.as_deref(),
            ) else {
                continue;
            };
            let _ = self.conn.execute(
                "UPDATE api_keys SET usage_script = ?1 WHERE id = ?2",
                rusqlite::params![script, id],
            );
        }
    }

    fn run_alter_migrations(&self) {
        // These are safe to run even if columns already exist — we just ignore errors
        let alter_statements = [
            "ALTER TABLE providers ADD COLUMN http_proxy TEXT",
            "ALTER TABLE providers ADD COLUMN website TEXT",
            "ALTER TABLE providers ADD COLUMN remark TEXT",
            "ALTER TABLE providers ADD COLUMN token TEXT",
            "ALTER TABLE providers ADD COLUMN token_secret_ref TEXT",
            "ALTER TABLE providers ADD COLUMN icon TEXT",
            "ALTER TABLE providers ADD COLUMN usage_type TEXT DEFAULT 'none'",
            "ALTER TABLE providers ADD COLUMN usage_url TEXT",
            "ALTER TABLE providers ADD COLUMN usage_path TEXT",
            "ALTER TABLE providers ADD COLUMN usage_headers TEXT",
            "ALTER TABLE providers ADD COLUMN cached_usage TEXT",
            "ALTER TABLE providers ADD COLUMN last_usage_checked_at TEXT",
            "ALTER TABLE providers ADD COLUMN wallet_balance_user_id TEXT",
            "ALTER TABLE providers ADD COLUMN sort_order INTEGER DEFAULT 0",
            // These four only ever existed in CREATE TABLE, so databases that
            // predate the balance feature never got them. Add them before the
            // v3.10.0 columns that build on top.
            "ALTER TABLE providers ADD COLUMN wallet_balance_type TEXT DEFAULT 'none'",
            "ALTER TABLE providers ADD COLUMN wallet_balance_url TEXT",
            "ALTER TABLE providers ADD COLUMN wallet_balance_path TEXT",
            "ALTER TABLE providers ADD COLUMN wallet_balance_headers TEXT",
            // v3.10.0: template origin and the per-provider key defaults.
            "ALTER TABLE providers ADD COLUMN preset_id TEXT NOT NULL DEFAULT 'custom'",
            // v3.19.0: the quota scope, so a key-scoped provider never reopens
            // with an account query block.
            "ALTER TABLE providers ADD COLUMN query_scope TEXT NOT NULL DEFAULT 'account'",
            "ALTER TABLE providers ADD COLUMN default_key_config TEXT",
            "ALTER TABLE providers ADD COLUMN cached_wallet_balance_currency TEXT",
            "ALTER TABLE providers ADD COLUMN request_adapter TEXT NOT NULL DEFAULT 'none'",
            // Missing columns start off; an existing flag is never rewritten:
            // historical default-on and explicit opt-in have no provenance.
            "ALTER TABLE providers ADD COLUMN responses_rectifier INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE api_keys ADD COLUMN is_active INTEGER DEFAULT 1",
            "ALTER TABLE api_keys ADD COLUMN config TEXT",
            "ALTER TABLE api_keys ADD COLUMN types TEXT DEFAULT '[\\\"claude_code\\\"]'",
            "ALTER TABLE api_keys ADD COLUMN usage_type TEXT DEFAULT 'none'",
            "ALTER TABLE api_keys ADD COLUMN usage_url TEXT",
            "ALTER TABLE api_keys ADD COLUMN usage_path TEXT",
            "ALTER TABLE api_keys ADD COLUMN usage_headers TEXT",
            "ALTER TABLE api_keys ADD COLUMN cached_usage TEXT",
            "ALTER TABLE api_keys ADD COLUMN last_usage_checked_at TEXT",
            "ALTER TABLE api_keys ADD COLUMN client_configs TEXT",
            // v3.11.0: the account and quota queries as editable scripts.
            "ALTER TABLE providers ADD COLUMN wallet_balance_script TEXT",
            "ALTER TABLE api_keys ADD COLUMN usage_script TEXT",
            // v3.18.0: the query switches and catalogue schemes.
            "ALTER TABLE providers ADD COLUMN query_config TEXT",
            "ALTER TABLE api_keys ADD COLUMN query_config TEXT",
            "ALTER TABLE providers ADD COLUMN request_headers TEXT",
            "ALTER TABLE api_keys ADD COLUMN secret_ref TEXT",
            "ALTER TABLE projects ADD COLUMN api_key_id TEXT REFERENCES api_keys(id) ON DELETE SET NULL",
            "ALTER TABLE projects ADD COLUMN terminal_type TEXT DEFAULT 'iterm2'",
            "ALTER TABLE projects ADD COLUMN remark TEXT",
            "ALTER TABLE projects ADD COLUMN cli_type TEXT DEFAULT 'claude_code'",
            "ALTER TABLE projects ADD COLUMN prelaunch_command TEXT",
            "ALTER TABLE projects ADD COLUMN group_name TEXT",
            // Snapshot columns on request_logs — preserve display names after entity deletion
            "ALTER TABLE request_logs ADD COLUMN key_alias TEXT",
            "ALTER TABLE request_logs ADD COLUMN provider_name TEXT",
            "ALTER TABLE request_logs ADD COLUMN project_name TEXT",
            "ALTER TABLE api_keys ADD COLUMN model_mapping TEXT",
            // proxy_sessions records the client marker for config-takeover routing.
            "ALTER TABLE proxy_sessions ADD COLUMN cli_type TEXT",
            "ALTER TABLE proxy_sessions ADD COLUMN session_kind TEXT NOT NULL DEFAULT 'managed'",
            "ALTER TABLE proxy_sessions ADD COLUMN last_seen_at TEXT",
            "ALTER TABLE proxy_sessions ADD COLUMN expires_at TEXT",
            "ALTER TABLE proxy_sessions ADD COLUMN revoked_at TEXT",
            "ALTER TABLE proxy_sessions ADD COLUMN revoked_reason TEXT",
            // v3.15.0: persistent gateway outlets reused proxy_sessions.
            "ALTER TABLE proxy_sessions ADD COLUMN display_name TEXT",
            "ALTER TABLE proxy_sessions ADD COLUMN is_active INTEGER NOT NULL DEFAULT 1",
            // v3.16.0: each gateway outlet stores its own connection overrides.
            "ALTER TABLE proxy_sessions ADD COLUMN gateway_connection_config TEXT",
            "ALTER TABLE proxy_sessions ADD COLUMN gateway_model_policy TEXT",
            // v3.7.0: failed requests are recorded too, so every row states its outcome.
            "ALTER TABLE request_logs ADD COLUMN outcome TEXT",
            // Measured output span; historical rows intentionally stay NULL.
            "ALTER TABLE request_logs ADD COLUMN last_token_ms INTEGER",
            "ALTER TABLE request_logs ADD COLUMN request_kind TEXT",
            // v3.10.0: ties one request's row to its console events and audit summary.
            "ALTER TABLE request_logs ADD COLUMN request_id TEXT",
            // Scheme A: decouple client configurations into client_profiles.
            "ALTER TABLE proxy_sessions ADD COLUMN client_profile_id TEXT",
            "ALTER TABLE managed_instances ADD COLUMN client_profile_id TEXT",
            "ALTER TABLE project_client_bindings ADD COLUMN client_profile_id TEXT",
            // v3.25.0: Antigravity failure signal. `retry_count` is the number of
            // failed HTTP attempts that preceded a generation; `failed` marks a
            // generation whose completion step reported an API error.
            "ALTER TABLE antigravity_usage_events ADD COLUMN retry_count INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE antigravity_usage_events ADD COLUMN failed INTEGER NOT NULL DEFAULT 0",
            // Upstream request model (post-mapping) and actual upstream response model.
            "ALTER TABLE request_logs ADD COLUMN upstream_request_model TEXT",
            "ALTER TABLE request_logs ADD COLUMN response_model TEXT",
            // Key-level independent quota credentials and custom script storage.
            "ALTER TABLE api_keys ADD COLUMN access_token TEXT",
            "ALTER TABLE api_keys ADD COLUMN account_user_id TEXT",
            "ALTER TABLE api_keys ADD COLUMN custom_usage_script TEXT",
            // Persisted query connection config for provider model catalog modal.
            "ALTER TABLE provider_model_catalogs ADD COLUMN query_config_json TEXT",
        ];

        for stmt in &alter_statements {
            let _ = self.conn.execute(stmt, []);
        }

        self.lift_queries_onto_scripts();

        // Created after the ALTERs so the column exists on upgraded databases too.
        // Pre-v3.10.0 rows keep a NULL request_id; nothing guesses an association.
        let _ = self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_request_logs_request_id ON request_logs(request_id)",
            [],
        );
        let _ = self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_request_logs_session_route_created
             ON request_logs(session_id, provider_id, api_key_id, created_at DESC)",
            [],
        );

        // Pre-v3.7.0 rows only existed when usage parsed, i.e. the request had
        // succeeded. Backfilling keeps the new outcome filters meaningful over
        // history instead of leaving it NULL.
        let _ = self.conn.execute(
            "UPDATE request_logs SET outcome = 'success' WHERE outcome IS NULL",
            [],
        );

        // Backfill lifecycle metadata for sessions created before v3.3.0. This
        // must run once: the legacy rows received the 'managed' default from the
        // ALTER, while newer rows set session_kind explicitly. Running it every
        // boot would rewrite gateway outlets back to 'manual'.
        let lifecycle_backfilled = self
            .settings_get_value("migration.proxy_session_lifecycle")
            .ok()
            .flatten()
            .is_some();
        if !lifecycle_backfilled {
            let _ = self.conn.execute(
                "UPDATE proxy_sessions
                 SET session_kind = CASE
                       WHEN project_id IS NULL AND cli_type IN ('codex', 'codex-app', 'claude_desktop')
                         THEN 'desktop'
                       WHEN project_id IS NULL THEN 'manual'
                       ELSE 'managed'
                     END,
                     last_seen_at = COALESCE(last_seen_at, created_at)",
                [],
            );
            let _ = self.settings_set_value("migration.proxy_session_lifecycle", "1");
        }
        // Older builds ran the backfill on every boot, which rewrote gateway
        // rows to 'manual' while keeping display_name. Restore them idempotently.
        let _ = self.conn.execute(
            "UPDATE proxy_sessions SET session_kind = 'gateway'
             WHERE display_name IS NOT NULL
               AND cli_type IS NULL
               AND session_kind != 'gateway'",
            [],
        );

        // v3.2.0: Migrate api_keys.types from legacy 'claude' to ClientKind 'claude_code'.
        // Codex terminal launch removed; only 3 clients: claude_code / codex / claude_desktop.
        self.migrate_api_key_types_to_client_kind();
        self.migrate_projects_cli_type_to_client_kind();
        self.backfill_project_client_bindings();

        // v3.2.3: Drop transform-related columns (provider_type, api_format, transform_enabled).
        self.drop_transform_columns();
    }

    /// One-time snapshot of the connection settings the old gateway branch
    /// implicitly read from the bound key's `clientConfigs.claude_code`.
    ///
    /// Marker-guarded and transactional: a failure (including corrupt JSON in a
    /// key's client configuration) rolls the whole step back and leaves the
    /// column NULL so the next boot can retry. Values that are already stored
    /// are never overwritten. The copied strings are not validated: an invalid
    /// historical URL/User-Agent stays visible for repair and is only refused
    /// when it is used or re-saved.
    fn migrate_gateway_connection_config(&self) -> Result<(), rusqlite::Error> {
        const MARKER: &str = "migration.gatewayConnectionConfig.v1";
        if self.settings_get_value(MARKER)?.is_some() {
            return Ok(());
        }
        let transaction = self.conn.unchecked_transaction()?;
        let legacy_rows: Vec<(String, Option<String>)> = {
            let mut statement = transaction.prepare(
                "SELECT ps.session_token, k.client_configs
                 FROM proxy_sessions ps
                 LEFT JOIN api_keys k ON k.id = ps.api_key_id
                 WHERE ps.session_kind = 'gateway'
                   AND ps.gateway_connection_config IS NULL",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (session_token, client_configs) in legacy_rows {
            let config = snapshot_legacy_gateway_config(client_configs.as_deref())?;
            let serialized = crate::shared_runtime::gateway_connection::config_to_json(&config)
                .map_err(connection_config_error)?;
            transaction.execute(
                "UPDATE proxy_sessions
                 SET gateway_connection_config = ?1
                 WHERE session_token = ?2 AND session_kind = 'gateway'
                   AND gateway_connection_config IS NULL",
                rusqlite::params![serialized, session_token],
            )?;
        }
        transaction.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, '1')",
            [MARKER],
        )?;
        transaction.commit()
    }

    fn restore_legacy_keychain_secrets(
        &self,
        reader: Option<&dyn LegacySecretReader>,
    ) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, value, secret_ref FROM api_keys
             WHERE secret_ref IS NOT NULL AND secret_ref != ''",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let legacy_keys = rows.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut stmt = self.conn.prepare(
            "SELECT id, token, token_secret_ref FROM providers
             WHERE token_secret_ref IS NOT NULL AND token_secret_ref != ''",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        let legacy_tokens = rows.collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let read_secret = |reference: &str| {
            reader
                .ok_or_else(|| LegacySecretReadError::Unavailable(reference.to_string()))?
                .get(reference)
        };
        let restored_keys = legacy_keys
            .into_iter()
            .map(|(id, value, reference)| {
                if value.is_empty() {
                    read_secret(&reference).map(|secret| (id, secret))
                } else {
                    Ok((id, value))
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(keychain_migration::to_sqlite_error)?;
        let restored_tokens = legacy_tokens
            .into_iter()
            .map(
                |(id, token, reference)| match token.filter(|value| !value.is_empty()) {
                    Some(token) => Ok((id, token)),
                    None => read_secret(&reference).map(|secret| (id, secret)),
                },
            )
            .collect::<Result<Vec<_>, _>>()
            .map_err(keychain_migration::to_sqlite_error)?;

        let transaction = self.conn.unchecked_transaction()?;
        for (id, value) in restored_keys {
            transaction.execute(
                "UPDATE api_keys SET value = ?1, secret_ref = NULL WHERE id = ?2",
                rusqlite::params![value, id],
            )?;
        }
        for (id, token) in restored_tokens {
            transaction.execute(
                "UPDATE providers SET token = ?1, token_secret_ref = NULL WHERE id = ?2",
                rusqlite::params![token, id],
            )?;
        }
        transaction.commit()
    }

    fn backfill_project_client_bindings(&self) {
        let _ = self.conn.execute(
            "INSERT OR IGNORE INTO project_client_bindings
                (project_id, cli_type, provider_id, api_key_id, terminal_type, prelaunch_command)
             SELECT id,
                    CASE WHEN cli_type = 'claude' THEN 'claude_code' ELSE cli_type END,
                    provider_id,
                    api_key_id,
                    COALESCE(terminal_type, 'iterm2'),
                    prelaunch_command
             FROM projects
             WHERE cli_type IS NOT NULL AND cli_type != ''",
            [],
        );
    }

    /// Migrate api_keys.types: replace 'claude' with 'claude_code' (v3.2.0 ClientKind).
    /// Idempotent — safe to run multiple times.
    fn migrate_api_key_types_to_client_kind(&self) {
        let _ = self.conn.execute(
            r#"
            UPDATE api_keys
            SET types = REPLACE(types, '"claude"', '"claude_code"')
            WHERE types LIKE '%"claude"%'
            "#,
            [],
        );
    }

    /// Migrate projects.cli_type: 'claude' → 'claude_code' (v3.2.0 ClientKind).
    fn migrate_projects_cli_type_to_client_kind(&self) {
        let _ = self.conn.execute(
            r#"
            UPDATE projects
            SET cli_type = 'claude_code'
            WHERE cli_type = 'claude'
            "#,
            [],
        );
    }

    /// v3.2.3: Drop transform-related columns (provider_type, api_format, transform_enabled).
    /// SQLite 3.35.0+ supports DROP COLUMN; older versions silently ignore the error.
    fn drop_transform_columns(&self) {
        let drop_statements = [
            "ALTER TABLE providers DROP COLUMN type",
            "ALTER TABLE providers DROP COLUMN api_format",
            "ALTER TABLE providers DROP COLUMN transform_enabled",
            "ALTER TABLE api_keys DROP COLUMN api_format",
            "ALTER TABLE api_keys DROP COLUMN transform_enabled",
        ];

        for stmt in &drop_statements {
            let _ = self.conn.execute(stmt, []);
        }
    }
}

/// Get the app data directory name based on build mode
fn app_data_dir_name() -> &'static str {
    if cfg!(debug_assertions) {
        "com.mipawn.cc-use.dev"
    } else {
        "com.mipawn.cc-use"
    }
}

/// Get the application data directory
pub fn app_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|p| p.join(app_data_dir_name()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeLegacySecretReader {
        values: HashMap<String, String>,
    }

    impl LegacySecretReader for FakeLegacySecretReader {
        fn get(&self, reference: &str) -> Result<String, LegacySecretReadError> {
            self.values
                .get(reference)
                .cloned()
                .ok_or_else(|| LegacySecretReadError::Backend("access denied".to_string()))
        }
    }

    #[test]
    fn time_ranges_include_rolling_and_calendar_periods() {
        let db = Database::new_in_memory().unwrap();

        let rolling_week = db.time_range_where("created_at", "week");
        let rolling_month = db.time_range_where("created_at", "last30Days");
        let rolling_year = db.time_range_where("created_at", "lastYear");
        let current_year = db.time_range_where("created_at", "year");
        assert!(rolling_week.contains("'-6 days'"));
        assert!(rolling_month.contains("'-29 days'"));
        assert!(rolling_year.contains("'-364 days'"));
        assert!(current_year.contains("'start of year'"));
    }

    fn seed_legacy_keychain_references(db: &Database) {
        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, token, token_secret_ref)
                 VALUES ('provider-1', 'Provider', 'https://example.com', NULL, 'provider-token:provider-1')",
                [],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, secret_ref)
                 VALUES ('key-1', 'provider-1', '', 'api-key:key-1')",
                [],
            )
            .unwrap();
    }

    #[test]
    fn restores_v330_keychain_secrets_to_sqlite() {
        let db = Database::new_in_memory().unwrap();
        seed_legacy_keychain_references(&db);
        let reader = FakeLegacySecretReader {
            values: HashMap::from([
                ("api-key:key-1".to_string(), "sk-restored".to_string()),
                (
                    "provider-token:provider-1".to_string(),
                    "token-restored".to_string(),
                ),
            ]),
        };

        db.restore_legacy_keychain_secrets(Some(&reader)).unwrap();

        let (value, secret_ref): (String, Option<String>) = db
            .conn
            .query_row(
                "SELECT value, secret_ref FROM api_keys WHERE id = 'key-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let (token, token_secret_ref): (Option<String>, Option<String>) = db
            .conn
            .query_row(
                "SELECT token, token_secret_ref FROM providers WHERE id = 'provider-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();

        assert_eq!(value, "sk-restored");
        assert!(secret_ref.is_none());
        assert_eq!(token.as_deref(), Some("token-restored"));
        assert!(token_secret_ref.is_none());
    }

    #[test]
    fn failed_keychain_restore_preserves_database_references() {
        let db = Database::new_in_memory().unwrap();
        seed_legacy_keychain_references(&db);
        let reader = FakeLegacySecretReader {
            values: HashMap::new(),
        };

        assert!(db.restore_legacy_keychain_secrets(Some(&reader)).is_err());

        let (value, secret_ref): (String, Option<String>) = db
            .conn
            .query_row(
                "SELECT value, secret_ref FROM api_keys WHERE id = 'key-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(value.is_empty());
        assert_eq!(secret_ref.as_deref(), Some("api-key:key-1"));
    }

    #[test]
    fn existing_plaintext_clears_stale_reference_without_keychain_access() {
        let db = Database::new_in_memory().unwrap();
        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, token, token_secret_ref)
                 VALUES ('provider-1', 'Provider', 'https://example.com', 'plain-token', 'stale-provider-ref')",
                [],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, secret_ref)
                 VALUES ('key-1', 'provider-1', 'plain-key', 'stale-key-ref')",
                [],
            )
            .unwrap();

        db.restore_legacy_keychain_secrets(None).unwrap();

        let refs: (Option<String>, Option<String>) = db
            .conn
            .query_row(
                "SELECT api_keys.secret_ref, providers.token_secret_ref
                 FROM api_keys JOIN providers ON providers.id = api_keys.provider_id
                 WHERE api_keys.id = 'key-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(refs, (None, None));
    }
    /// Reads `pragma_table_info` for one table.
    fn table_columns(db: &Database, table: &str) -> Vec<String> {
        let mut statement = db
            .conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap();
        let columns = statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        columns
    }

    #[test]
    fn legacy_antigravity_table_gains_the_failure_columns() {
        let db = Database::new_in_memory().unwrap();
        for column in ["retry_count", "failed"] {
            db.conn
                .execute(
                    &format!(
                        "ALTER TABLE antigravity_usage_events DROP COLUMN {}",
                        column
                    ),
                    [],
                )
                .unwrap_or_else(|error| panic!("drop {}: {}", column, error));
        }
        let before = table_columns(&db, "antigravity_usage_events");
        assert!(!before.contains(&"failed".to_string()));
        assert!(!before.contains(&"retry_count".to_string()));

        db.run_alter_migrations();

        let after = table_columns(&db, "antigravity_usage_events");
        for column in ["retry_count", "failed"] {
            assert!(after.contains(&column.to_string()), "{} missing", column);
        }
        // Rows that predate the columns must read as "no retries, no failure".
        db.conn
            .execute(
                "INSERT INTO antigravity_usage_events
                    (id, source, conversation_id, gen_idx, response_key, created_at)
                 VALUES ('legacy', 'antigravity_desktop', 'conv', 0, 'r', '2026-11-27T00:00:00.000+00:00')",
                [],
            )
            .unwrap();
        let (failed, retries): (i64, i64) = db
            .conn
            .query_row(
                "SELECT failed, retry_count FROM antigravity_usage_events WHERE id = 'legacy'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((failed, retries), (0, 0));
    }

    #[test]
    fn the_failure_signal_upgrade_reindexes_antigravity_once() {
        let db = Database::new_in_memory().unwrap();
        // A v3.24.0 install: the conversation is indexed with an unchanged
        // fingerprint, so no later pass would ever re-read it.
        let seed = |size: i64, stamp: &str| {
            db.conn
                .execute(
                    "INSERT OR REPLACE INTO antigravity_sync_files
                        (file_path, source, conversation_id, db_size, db_mtime_ns,
                         wal_size, wal_mtime_ns, synced_at)
                     VALUES ('/tmp/conv.db', 'antigravity_desktop', 'conv', ?1, 1, 0, 0, ?2)",
                    rusqlite::params![size, stamp],
                )
                .unwrap();
        };
        let indexed = || -> i64 {
            db.conn
                .query_row("SELECT COUNT(*) FROM antigravity_sync_files", [], |row| {
                    row.get(0)
                })
                .unwrap()
        };
        seed(10, "x");
        // Fresh databases are marked during `run_migrations`, so drop the marker
        // to model a database created before this release.
        db.conn
            .execute(
                "DELETE FROM settings WHERE key = ?1",
                [ANTIGRAVITY_FAILURE_SIGNAL_MARKER],
            )
            .unwrap();

        // The sweep lives in the migration entry point, after the ALTERs.
        db.run_migrations(None).unwrap();
        assert_eq!(indexed(), 0, "the upgrade must force one full re-read");

        // Only once: an index written afterwards survives.
        seed(11, "y");
        db.run_migrations(None).unwrap();
        assert_eq!(indexed(), 1, "the sweep is one-shot");
    }

    /// A database created before v3.10.0 must gain the new columns *and* the
    /// balance columns that only ever existed in CREATE TABLE, which older
    /// installs therefore never got.
    #[test]
    fn legacy_provider_table_gains_every_missing_column() {
        let db = Database::new_in_memory().unwrap();
        for column in [
            "preset_id",
            "query_scope",
            "default_key_config",
            "wallet_balance_type",
            "wallet_balance_url",
            "wallet_balance_path",
            "wallet_balance_headers",
        ] {
            db.conn
                .execute(&format!("ALTER TABLE providers DROP COLUMN {}", column), [])
                .unwrap_or_else(|error| panic!("drop {}: {}", column, error));
        }

        db.run_alter_migrations();

        let mut stmt = db
            .conn
            .prepare("SELECT name FROM pragma_table_info('providers')")
            .unwrap();
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for column in [
            "preset_id",
            "query_scope",
            "default_key_config",
            "wallet_balance_type",
            "wallet_balance_url",
            "wallet_balance_path",
            "wallet_balance_headers",
        ] {
            assert!(columns.contains(&column.to_string()), "{} restored", column);
        }

        // A row written after the migration reads back with the defaults the
        // new column prescribes rather than failing on the added field.
        let provider = db
            .provider_create(&crate::models::CreateProviderInput {
                request_headers: None,
                wallet_balance_script: None,
                name: "legacy".to_string(),
                base_url: "https://example.com".to_string(),
                http_proxy: None,
                website: None,
                remark: None,
                token: None,
                icon: None,
                wallet_balance_type: None,
                wallet_balance_url: None,
                wallet_balance_path: None,
                wallet_balance_headers: None,
                wallet_balance_user_id: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                preset_id: None,
                default_key_config: None,
                request_adapter: None,
                responses_rectifier: None,
                query_config: None,
            })
            .unwrap();
        assert_eq!(provider.preset_id, "custom");
        assert!(provider.default_key_config.is_none());
    }

    /// A database written before the script model keeps its queries.
    ///
    /// The lift is pure-function tested in `account_scripts`; this is the half
    /// that only a real database can prove — that the rows are found, that the
    /// right columns are read, and that the result is written back.
    #[test]
    fn a_pre_script_database_has_its_queries_written_out() {
        let db = Database::new_in_memory().expect("in-memory database");

        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, wallet_balance_type, wallet_balance_url,
                    wallet_balance_headers, wallet_balance_path, usage_type, preset_id, request_adapter)
                 VALUES ('p1', 'relay', 'https://relay.example.com', 'custom', '{baseUrl}/api/user/balance',
                    '{\"Authorization\": \"Bearer {key}\"}', 'data.balance', 'none', 'custom', 'none')",
                [],
            )
            .expect("legacy provider");

        db.conn
            .execute(
                "INSERT INTO api_keys (id, provider_id, value, types, usage_type, usage_url,
                    usage_headers, usage_path)
                 VALUES ('k1', 'p1', 'sk-live', '[\"claude_code\"]', 'newapi',
                    '{baseUrl}/api/usage/token/', '{\"Authorization\": \"Bearer {key}\"}', 'data.total_available')",
                [],
            )
            .expect("legacy key");

        db.run_alter_migrations();

        let provider = db.provider_get("p1").unwrap().expect("provider");
        let script = provider
            .wallet_balance_script
            .expect("provider script lifted");
        // The address the provider was actually using survives, with the
        // placeholders rewritten to the ones scripts substitute.
        assert!(script.contains("{{baseUrl}}/api/user/balance"));
        assert!(script.contains("Bearer {{apiKey}}"));
        assert!(script.contains(r#"response["data"]["balance"]"#));

        let key = db.api_key_get("k1").unwrap().expect("key");
        let key_script = key.usage_script.expect("key script lifted");
        // A key asks a different route than the account does.
        assert!(key_script.contains("{{baseUrl}}/api/usage/token/"));
        assert!(!key_script.contains("/api/user/self"));
    }

    /// The lift is a one-time translation, not a rewrite on every start.
    #[test]
    fn a_provider_that_already_has_a_script_keeps_it() {
        let db = Database::new_in_memory().expect("in-memory database");

        db.conn
            .execute(
                "INSERT INTO providers (id, name, base_url, wallet_balance_type, preset_id,
                    request_adapter, wallet_balance_script)
                 VALUES ('p1', 'relay', 'https://relay.example.com', 'deepseek', 'custom', 'none',
                    '({ request: { url: \"https://mine.example.com\" }, extractor: () => ({}) })')",
                [],
            )
            .expect("provider");

        db.run_alter_migrations();

        let script = db
            .provider_get("p1")
            .unwrap()
            .expect("provider")
            .wallet_balance_script
            .expect("script");
        assert!(script.contains("https://mine.example.com"));
    }
    #[test]
    fn explicitly_disabled_queries_are_not_restored_on_restart() {
        let db = Database::new_in_memory().unwrap();
        db.conn.execute("INSERT INTO providers (id, name, base_url, wallet_balance_type, wallet_balance_script) VALUES ('disabled', 'disabled', 'https://example.com', 'deepseek', '')", []).unwrap();
        db.conn.execute("INSERT INTO api_keys (id, provider_id, value, usage_type, usage_script) VALUES ('disabled-key', 'disabled', 'test', 'newapi', '')", []).unwrap();
        db.run_alter_migrations();
        let provider_script: String = db
            .conn
            .query_row(
                "SELECT wallet_balance_script FROM providers WHERE id='disabled'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let key_script: String = db
            .conn
            .query_row(
                "SELECT usage_script FROM api_keys WHERE id='disabled-key'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(provider_script, "");
        assert_eq!(key_script, "");
    }
}
