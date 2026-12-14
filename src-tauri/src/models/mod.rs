use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub mod request_log_filter;
pub use request_log_filter::{
    RequestLogFilter, RequestLogOutcome, RequestLogPopulation, RequestLogSource,
};

// ── Provider ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub http_proxy: Option<String>,
    pub website: Option<String>,
    pub remark: Option<String>,
    pub token: Option<String>,
    pub icon: Option<String>,
    // Balance
    pub wallet_balance_type: String,
    pub wallet_balance_url: Option<String>,
    pub wallet_balance_path: Option<String>,
    pub wallet_balance_headers: Option<String>,
    pub wallet_balance_user_id: Option<String>,
    pub cached_wallet_balance: Option<f64>,
    /// Currency the cached balance was quoted in; `None` when unknown, which
    /// the UI shows without a symbol rather than assuming dollars.
    #[serde(default)]
    pub cached_wallet_balance_currency: Option<String>,
    pub last_balance_checked_at: Option<String>,
    // Usage
    pub usage_type: String,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    pub cached_usage: Option<UsageData>,
    pub last_usage_checked_at: Option<String>,
    pub is_active: bool,
    pub sort_order: i32,
    /// v3.10.0: which template this account started from. Descriptive only —
    /// it never locks a field, and behaviour is always read from the stored
    /// configuration rather than re-derived from this id.
    #[serde(default = "crate::shared_runtime::default_preset_id")]
    pub preset_id: String,
    /// v3.19.0: which scope this provider's quota is asked in. `account` is the
    /// provider-level account query; `key` means the quota belongs to each API
    /// key (one key is one account) and every key opts into its own scheme.
    /// Derived from the creation preset and preserved on update.
    #[serde(default = "crate::shared_runtime::default_query_scope_string")]
    pub query_scope: String,
    /// v3.10.0: the configuration a new key for this provider inherits.
    #[serde(default)]
    pub default_key_config: Option<crate::shared_runtime::DefaultKeyConfig>,
    /// v3.10.0: request-shaping adapter id. An unknown value is reported as
    /// unsupported rather than silently ignored.
    #[serde(default = "crate::shared_runtime::default_request_adapter_string")]
    pub request_adapter: String,
    /// v3.21.0: whether the gateway rectifies resource-bound `/responses`
    /// state (reasoning items, item ids, encrypted content) after the upstream
    /// rejects it. Missing flags default to off; saved preferences are preserved.
    #[serde(default)]
    pub responses_rectifier: bool,
    /// v3.11.0: the account query — request and reader in one editable script.
    /// Empty means the provider has no account query configured.
    #[serde(default)]
    pub wallet_balance_script: Option<String>,
    /// v3.12.0: extra headers this provider's inference traffic carries, as a
    /// JSON object. Additive: a header the client sent is never overwritten.
    #[serde(default)]
    pub request_headers: Option<String>,
    /// v3.18.0: the account query switch and the catalogue scheme it runs.
    /// Absent on rows saved before a per-scheme switch existed, where a
    /// non-empty script was the intent.
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProviderInput {
    pub name: String,
    pub base_url: String,
    pub http_proxy: Option<String>,
    pub website: Option<String>,
    pub remark: Option<String>,
    pub token: Option<String>,
    pub icon: Option<String>,
    pub wallet_balance_type: Option<String>,
    pub wallet_balance_url: Option<String>,
    pub wallet_balance_path: Option<String>,
    pub wallet_balance_headers: Option<String>,
    pub wallet_balance_user_id: Option<String>,
    pub usage_type: Option<String>,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    pub wallet_balance_script: Option<String>,
    pub request_headers: Option<String>,
    /// Query switch + scheme. Absent lets the stored script decide (pre-config
    /// rows keep their implicit enabled state).
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    /// Origin template. Absent means the provider was created by hand.
    #[serde(default)]
    pub preset_id: Option<String>,
    /// Defaults a new key for this provider starts from.
    #[serde(default)]
    pub default_key_config: Option<crate::shared_runtime::DefaultKeyConfig>,
    /// Request-shaping adapter for this provider's traffic.
    #[serde(default)]
    pub request_adapter: Option<String>,
    /// `Some` toggles `/responses` rectification; absent leaves the default.
    #[serde(default)]
    pub responses_rectifier: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProviderInput {
    pub id: String,
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub http_proxy: Option<String>,
    pub website: Option<String>,
    pub remark: Option<String>,
    pub token: Option<String>,
    pub icon: Option<String>,
    pub wallet_balance_type: Option<String>,
    pub wallet_balance_url: Option<String>,
    pub wallet_balance_path: Option<String>,
    pub wallet_balance_headers: Option<String>,
    pub wallet_balance_user_id: Option<String>,
    pub usage_type: Option<String>,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    pub wallet_balance_script: Option<String>,
    pub request_headers: Option<String>,
    /// `Some` replaces the whole query config (enabling or disabling, with a
    /// scheme); absent leaves the stored one untouched.
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    pub is_active: Option<bool>,
    pub cached_wallet_balance: Option<f64>,
    pub cached_wallet_balance_currency: Option<String>,
    pub last_balance_checked_at: Option<String>,
    pub cached_usage: Option<UsageData>,
    pub last_usage_checked_at: Option<String>,
    /// Changing the origin label is allowed; it never rewrites other fields.
    #[serde(default)]
    pub preset_id: Option<String>,
    /// `Some` replaces the stored key defaults (an empty object clears them);
    /// absent leaves them as they are.
    #[serde(default)]
    pub default_key_config: Option<crate::shared_runtime::DefaultKeyConfig>,
    #[serde(default)]
    pub request_adapter: Option<String>,
    #[serde(default)]
    pub responses_rectifier: Option<bool>,
}

// ── API Key ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    pub id: String,
    pub provider_id: String,
    pub alias: Option<String>,
    pub value: String,
    pub types: Vec<String>,
    pub priority: i32,
    pub is_exhausted: bool,
    pub is_active: bool,
    pub config: Option<serde_json::Value>,
    // Key-level usage
    pub usage_type: String,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    pub cached_usage: Option<UsageData>,
    pub last_usage_checked_at: Option<String>,
    pub model_mapping: Option<String>,
    pub client_configs: Option<serde_json::Value>,
    /// v3.11.0: this key's own quota query.
    #[serde(default)]
    pub usage_script: Option<String>,
    /// v3.18.0: this key's quota query switch and scheme.
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    /// Key-level account query token (e.g. New API AccessToken), stored independently
    /// so switching query schemes never overwrites it.
    #[serde(default)]
    pub access_token: Option<String>,
    /// Key-level account query user id (e.g. New API New-Api-User), stored independently.
    #[serde(default)]
    pub account_user_id: Option<String>,
    /// Key-level custom query script, stored independently from built-in scheme scripts.
    #[serde(default)]
    pub custom_usage_script: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateApiKeyInput {
    pub provider_id: String,
    pub alias: Option<String>,
    pub value: String,
    pub types: Option<Vec<String>>,
    pub priority: Option<i32>,
    pub is_active: Option<bool>,
    pub config: Option<serde_json::Value>,
    pub usage_type: Option<String>,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    pub usage_script: Option<String>,
    /// Quota switch + scheme; absent keeps the stored value.
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub account_user_id: Option<String>,
    #[serde(default)]
    pub custom_usage_script: Option<String>,
    pub model_mapping: Option<String>,
    pub client_configs: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateApiKeyInput {
    pub id: String,
    pub alias: Option<String>,
    pub value: Option<String>,
    pub types: Option<Vec<String>>,
    pub priority: Option<i32>,
    pub is_exhausted: Option<bool>,
    pub is_active: Option<bool>,
    pub config: Option<serde_json::Value>,
    pub usage_type: Option<String>,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    pub usage_script: Option<String>,
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub account_user_id: Option<String>,
    #[serde(default)]
    pub custom_usage_script: Option<String>,
    pub cached_usage: Option<UsageData>,
    pub last_usage_checked_at: Option<String>,
    pub model_mapping: Option<String>,
    pub client_configs: Option<serde_json::Value>,
}

// ── Project ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub group_name: Option<String>,
    pub remark: Option<String>,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    pub cli_type: String,
    pub terminal_type: String,
    pub prelaunch_command: Option<String>,
    pub last_opened_at: Option<String>,
    pub bindings: HashMap<String, ProjectClientBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectClientBinding {
    pub cli_type: String,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub client_profile_id: Option<String>,
    pub terminal_type: String,
    pub prelaunch_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertProjectBindingInput {
    pub cli_type: String,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub client_profile_id: Option<String>,
    pub terminal_type: Option<String>,
    pub prelaunch_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectInput {
    pub name: String,
    pub path: String,
    pub group_name: Option<String>,
    pub remark: Option<String>,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    pub cli_type: Option<String>,
    pub terminal_type: Option<String>,
    pub prelaunch_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectInput {
    pub id: String,
    pub name: Option<String>,
    pub group_name: Option<String>,
    pub remark: Option<String>,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    pub cli_type: Option<String>,
    pub terminal_type: Option<String>,
    pub prelaunch_command: Option<String>,
}

// ── Settings ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSettings {
    pub default_provider_type: String,
    pub proxy_port: i32,
    /// How the daemon binds its listener. Only `"lan"` opts into `0.0.0.0`;
    /// every other value (including a missing setting) means loopback-only.
    #[serde(default = "crate::shared_runtime::default_listen_scope_string")]
    pub proxy_listen_scope: String,
    pub default_terminal_type: String,
    pub close_to_tray: bool,
    /// Whether the local daemon should run. When false, the daemon is not
    /// started on launch and is not auto-restarted by the watchdog.
    pub daemon_enabled: bool,
    pub claude_config: Option<serde_json::Value>,
    pub codex_config: Option<serde_json::Value>,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            default_provider_type: "claude".to_string(),
            proxy_port: 12345,
            proxy_listen_scope: crate::shared_runtime::default_listen_scope_string(),
            default_terminal_type: "iterm2".to_string(),
            close_to_tray: true,
            daemon_enabled: true,
            claude_config: None,
            codex_config: None,
        }
    }
}

// ── Proxy ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyStatus {
    pub is_running: bool,
    pub port: i32,
    pub request_count: i32,
    pub last_error: Option<String>,
}

/// One reachable IPv4 entry for the gateway port, as shown in the settings and
/// gateway screens. Read-only view built by `shared_runtime::network`; it never
/// carries a management token, proxy session token or internal path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyLanAddress {
    pub ip: String,
    /// Ready-to-use `http://<ip>:<port>` base URL.
    pub url: String,
    /// Interface name (e.g. `en0`) so Wi-Fi can be told from Ethernet.
    pub interface: Option<String>,
}

/// Network description for the gateway/settings screens: the current port, the
/// normalized listen scope and every LAN entry another device can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyLanInfo {
    pub port: u16,
    /// `"loopback"` or `"lan"`; never the raw stored value.
    pub scope: String,
    pub addresses: Vec<ProxyLanAddress>,
}

/// Connection overrides a gateway outlet applies to every path it serves.
///
/// `baseUrl`/`userAgent` are `None` when the gateway uses the provider default
/// / keeps the inbound request's value. `authScheme` is always explicit: a
/// gateway must never guess how to authenticate the bound key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConnectionConfig {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default = "default_gateway_auth_scheme")]
    pub auth_scheme: String,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strict_model_catalog: bool,
}

pub fn default_gateway_auth_scheme() -> String {
    "auto".to_string()
}

impl Default for GatewayConnectionConfig {
    fn default() -> Self {
        Self {
            base_url: None,
            auth_scheme: default_gateway_auth_scheme(),
            user_agent: None,
            strict_model_catalog: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelQueryConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default = "default_model_query_auth_scheme")]
    pub auth_scheme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
}

fn default_model_query_auth_scheme() -> String {
    "bearer".to_string()
}

impl Default for ProviderModelQueryConfig {
    fn default() -> Self {
        Self {
            api_key_id: None,
            base_url: None,
            auth_scheme: default_model_query_auth_scheme(),
            user_agent: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelCatalog {
    pub models: Vec<crate::shared_runtime::model_mapping::ClientModel>,
    pub revision: i64,
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_config: Option<ProviderModelQueryConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySession {
    pub session_token: String,
    pub provider_id: String,
    pub api_key_id: String,
    #[serde(default)]
    pub client_profile_id: Option<String>,
    pub project_id: Option<String>,
    pub created_at: String,
    pub session_kind: String,
    pub last_seen_at: String,
    pub expires_at: Option<String>,
    pub revoked_at: Option<String>,
    pub revoked_reason: Option<String>,
    // Client marker used by config-takeover routing and request logging.
    pub cli_type: Option<String>,
    // v3.15.0: only gateway rows use these two fields.
    pub display_name: Option<String>,
    pub is_active: bool,
    /// Gateway-only connection overrides; `None` for every other session row.
    pub connection_config: Option<GatewayConnectionConfig>,
}

// ── Client Profile (Scheme A: decoupled client configuration) ──

/// Per-profile upstream connection override. `None` fields inherit from provider / client default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ClientProfileConnectionConfig {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub auth_scheme: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
}

/// First-class client configuration profile (Claude Code, Grok Build, Codex Desktop, Claude Desktop).
/// References a Provider + ApiKey while owning ONLY this client's native settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientProfile {
    pub id: String,
    pub name: String,
    pub client_kind: String,
    pub provider_id: String,
    pub api_key_id: String,
    #[serde(default)]
    pub model_config: Option<String>,
    #[serde(default)]
    pub connection_config: Option<ClientProfileConnectionConfig>,
    #[serde(default)]
    pub launch_env: Option<serde_json::Value>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub sort_order: i32,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateClientProfileInput {
    pub name: String,
    pub client_kind: String,
    pub provider_id: String,
    pub api_key_id: String,
    #[serde(default)]
    pub model_config: Option<String>,
    #[serde(default)]
    pub connection_config: Option<ClientProfileConnectionConfig>,
    #[serde(default)]
    pub launch_env: Option<serde_json::Value>,
    #[serde(default)]
    pub is_default: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateClientProfileInput {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub model_config: Option<String>,
    #[serde(default)]
    pub connection_config: Option<ClientProfileConnectionConfig>,
    #[serde(default)]
    pub launch_env: Option<serde_json::Value>,
    #[serde(default)]
    pub is_default: Option<bool>,
}

/// A persistent local outlet bound to exactly one API key.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gateway {
    pub session_token: String,
    pub display_name: String,
    pub provider_id: String,
    pub provider_name: String,
    pub api_key_id: String,
    pub key_alias: Option<String>,
    pub is_active: bool,
    pub created_at: String,
    pub last_seen_at: String,
    /// Normalized overrides; a gateway without stored overrides reads back as
    /// `{ authScheme: "bearer" }` rather than an absent object.
    pub connection_config: GatewayConnectionConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalLaunchPreview {
    pub cli_type: String,
    pub env: std::collections::HashMap<String, String>,
    pub command: String,
    pub prelaunch_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedInstance {
    pub id: String,
    pub session_token: String,
    pub project_id: Option<String>,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    #[serde(default)]
    pub client_profile_id: Option<String>,
    pub cli_type: String,
    pub terminal_type: String,
    pub project_path: String,
    pub shell_pid: Option<i32>,
    pub process_pid: Option<i32>,
    pub status: String,
    pub assignment_source: Option<String>,
    pub last_seen_at: String,
    pub launched_at: String,
    pub stopped_at: Option<String>,
    pub stop_reason: Option<String>,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateManagedInstanceAssignmentInput {
    pub id: String,
    pub provider_id: String,
    pub api_key_id: String,
    #[serde(default)]
    pub client_profile_id: Option<String>,
    pub assignment_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedInstanceHeartbeatInput {
    pub instance_id: String,
    pub shell_pid: Option<i32>,
    pub process_pid: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedInstanceStopInput {
    pub instance_id: String,
    pub shell_pid: Option<i32>,
    pub process_pid: Option<i32>,
    pub stop_reason: Option<String>,
    pub exit_code: Option<i32>,
}

// ── Usage ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageData {
    pub total: Option<f64>,
    pub used: Option<f64>,
    pub remaining: Option<f64>,
    pub unit: Option<String>,
    pub is_unlimited: Option<bool>,
    pub expire_at: Option<String>,
    /// v3.10.0: rolling quota windows, for providers that meter by period
    /// rather than by a single balance. Empty for the amount-shaped providers,
    /// which keeps the shared model from being three hard-coded periods.
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    /// v3.10.0: per-group breakdowns, when the provider reports them. A group
    /// carries its own window set; groups are never averaged together.
    #[serde(default)]
    pub groups: Vec<UsageGroup>,
}

/// One metering period reported by a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    /// Stable id from the provider (`rolling`, `weekly`, `monthly`, ...), so a
    /// label change never breaks a saved preference.
    pub id: String,
    /// Display label; falls back to the id for a period this build has not
    /// been taught a name for.
    pub label: String,
    /// Percent used. `None` when the provider did not report one — never
    /// coerced to 0, which would read as "nothing used".
    pub used_percent: Option<f64>,
    /// When this window resets, as reported by the provider.
    pub resets_at: Option<String>,
    /// Provider-reported status (`ok`, `exhausted`, ...).
    pub status: Option<String>,
}

/// A named set of windows, for providers that meter per model or per plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageGroup {
    pub id: String,
    pub label: String,
    pub windows: Vec<UsageWindow>,
}

// ── Usage Log ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLog {
    pub id: String,
    pub project_id: Option<String>,
    pub project_name: String,
    pub provider_id: Option<String>,
    pub provider_name: Option<String>,
    pub api_key_id: Option<String>,
    pub api_key_alias: Option<String>,
    pub key_type: Option<String>,
    pub launched_at: String,
    pub duration: Option<i64>,
}

// ── Request Log ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestLog {
    pub id: String,
    pub provider_id: Option<String>,
    pub api_key_id: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub request_model: Option<String>,
    #[serde(default)]
    pub upstream_request_model: Option<String>,
    #[serde(default)]
    pub response_model: Option<String>,
    /// Recognized request purpose; absent on historical/unclassified requests.
    #[serde(default)]
    pub request_kind: Option<String>,
    /// v3.10.0: the proxy request id shared by this row, its console events and
    /// any audit summary. `None` on rows recorded before the column existed —
    /// nothing guesses an association for those.
    #[serde(default)]
    pub request_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub latency_ms: Option<i64>,
    pub first_token_ms: Option<i64>,
    /// Last generated content observed live. Historical/buffered rows lack it.
    #[serde(default)]
    pub last_token_ms: Option<i64>,
    pub status_code: Option<i32>,
    pub error_message: Option<String>,
    /// v3.7.0: `success` | `client_error` | `upstream_error` | `transport_error`.
    /// See `docs/v3.7.0/failed-request-logging.md`.
    pub outcome: Option<String>,
    pub is_streaming: bool,
    pub created_at: String,
    // Snapshot columns — preserve display names after entity deletion
    pub key_alias: Option<String>,
    pub provider_name: Option<String>,
    pub project_name: Option<String>,
}

// ── Statistics ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStats {
    pub total_launches: i64,
    pub unique_projects: i64,
    pub unique_keys: i64,
    pub by_project: Vec<ProjectUsageCount>,
    pub by_key: Vec<KeyUsageCount>,
    pub by_date: Vec<DateCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectUsageCount {
    pub project_id: String,
    pub project_name: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyUsageCount {
    pub key_id: String,
    pub key_alias: String,
    pub provider_name: String,
    pub key_type: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DateCount {
    pub date: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStatsSummary {
    /// Billable requests (carried tokens).
    pub total_requests: i64,
    /// Requests with outcome != success, counted over the full log.
    pub failed_requests: i64,
    pub total_input_tokens: i64,
    pub total_output_tokens: i64,
    pub total_cache_read_tokens: i64,
    pub total_cache_creation_tokens: i64,
    /// input + output + cache_read + cache_creation.
    pub total_tokens: i64,
    /// cache_read / (input + cache_read + cache_creation); 0 when no input side.
    pub cache_hit_rate: f64,
    pub avg_latency_ms: Option<f64>,
    #[serde(default)]
    pub avg_first_token_ms: Option<f64>,
    #[serde(default)]
    pub avg_output_tokens_per_second: Option<f64>,
    /// The scoped population mixes proxy latency with Antigravity generation
    /// time. The three performance averages above are then `None`, because
    /// averaging incomparable durations would invent a number.
    #[serde(default)]
    pub performance_mixed_sources: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTrendItem {
    pub date: String,
    /// All four buckets combined.
    pub tokens: i64,
    pub requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDimensionItem {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub tokens: i64,
    pub requests: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyModelUsageItem {
    pub date: String,
    pub model: String,
    pub tokens: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRequestLogDisplay {
    pub id: String,
    pub request_kind: Option<String>,
    /// v3.10.0: proxy request id, used to reach the console events and audit
    /// summary for this request. `None` on rows recorded before the column.
    #[serde(default)]
    pub request_id: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub upstream_request_model: Option<String>,
    #[serde(default)]
    pub response_model: Option<String>,
    pub key_alias: Option<String>,
    pub provider_name: Option<String>,
    pub project_name: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub latency_ms: Option<i64>,
    #[serde(default)]
    pub first_token_ms: Option<i64>,
    #[serde(default)]
    pub output_tokens_per_second: Option<f64>,
    pub status_code: Option<i32>,
    pub outcome: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    /// v3.24.0: `proxy` | `antigravity_desktop` | `antigravity_cli`.
    #[serde(default)]
    pub source: Option<String>,
    /// Antigravity only: the thinking/response split inside `output_tokens`.
    #[serde(default)]
    pub thinking_tokens: Option<i64>,
    #[serde(default)]
    pub response_tokens: Option<i64>,
    /// Antigravity only: pure streaming generation time after the first token.
    #[serde(default)]
    pub generation_ms: Option<i64>,
    /// Antigravity only: failed HTTP attempts before this generation succeeded.
    /// Proxy requests have no equivalent, so it stays `None` for them.
    #[serde(default)]
    pub retry_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaginatedRecentRequests {
    pub items: Vec<RecentRequestLogDisplay>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

/// Result of one Antigravity reconciliation pass. Counts describe file
/// bookkeeping, not usage: a rescanned conversation whose rows did not change
/// still counts as scanned only.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AntigravitySyncSummary {
    pub scanned_files: usize,
    pub updated_conversations: usize,
    pub removed_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageStatistics {
    pub summary: UsageStatsSummary,
    pub daily_model_usage: Vec<DailyModelUsageItem>,
    pub key_usage: Vec<UsageDimensionItem>,
    pub project_usage: Vec<UsageDimensionItem>,
    pub trend_granularity: String,
}

/// Provider/key-level observability. Unlike the global statistics summary,
/// request counts include failed requests so the success rate has one clear
/// denominator for deciding whether a route is usable.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceUsageSummary {
    pub total_tokens: i64,
    pub total_requests: i64,
    pub successful_requests: i64,
    pub failed_requests: i64,
    pub success_rate: f64,
    pub cache_hit_rate: f64,
    pub avg_latency_ms: Option<f64>,
    pub avg_first_token_ms: Option<f64>,
    #[serde(default)]
    pub avg_output_tokens_per_second: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceUsageTrendItem {
    pub date: String,
    pub tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub requests: i64,
    pub failed_requests: i64,
    pub success_rate: f64,
    pub cache_hit_rate: f64,
    pub avg_latency_ms: Option<f64>,
    pub avg_first_token_ms: Option<f64>,
    #[serde(default)]
    pub avg_output_tokens_per_second: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceUsageStatistics {
    pub summary: ResourceUsageSummary,
    pub daily_trend: Vec<ResourceUsageTrendItem>,
    pub trend_granularity: String,
}

/// Dashboard overview: a compact view of today's activity.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageOverview {
    pub today_tokens: i64,
    pub today_requests: i64,
    pub today_failed_requests: i64,
}

#[derive(Debug, Clone)]
pub struct GatewayRequestEvent {
    pub id: String,
    pub created_at: String,
    pub kind: String,
    pub method: String,
    pub path: String,
    pub status_code: Option<i32>,
    pub latency_ms: Option<i64>,
    pub provider_name: Option<String>,
    pub key_alias: Option<String>,
    pub is_streaming: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayMetricsWindow {
    pub window: String,
    pub total_requests: i64,
    pub successful_requests: i64,
    pub upstream_errors: i64,
    pub rejected_requests: i64,
    pub active_providers: i64,
    pub avg_latency_ms: Option<f64>,
    pub p95_latency_ms: Option<i64>,
    pub last_request_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentGatewayMetrics {
    pub windows: Vec<GatewayMetricsWindow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderGatewayMetrics {
    pub provider_name: String,
    pub total_requests: i64,
    pub successful_requests: i64,
    pub upstream_errors: i64,
    pub avg_latency_ms: Option<f64>,
    pub last_request_at: Option<String>,
}

// ── Import/Export ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportData {
    pub version: String,
    pub exported_at: String,
    pub providers: Vec<ExportProvider>,
    #[serde(default)]
    pub usage_logs: Vec<UsageLog>,
    #[serde(default)]
    pub request_logs: Vec<RequestLog>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProvider {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// Legacy field: this app no longer stores a provider type. Defaulted so a
    /// file from any generation still parses; nothing reads it back.
    #[serde(rename = "type", default)]
    pub provider_type: String,
    pub base_url: String,
    pub http_proxy: Option<String>,
    pub website: Option<String>,
    pub remark: Option<String>,
    pub icon: Option<String>,
    pub wallet_balance_type: Option<String>,
    pub wallet_balance_url: Option<String>,
    pub wallet_balance_path: Option<String>,
    pub wallet_balance_headers: Option<String>,
    pub usage_type: Option<String>,
    pub usage_url: Option<String>,
    pub usage_path: Option<String>,
    pub usage_headers: Option<String>,
    /// v3.11.0: the account query. Carried through an export so a provider
    /// keeps the query it was tuned with.
    #[serde(default)]
    pub wallet_balance_script: Option<String>,
    /// v3.12.0: extra headers this provider's traffic carries.
    #[serde(default)]
    pub request_headers: Option<String>,
    /// v3.10.0: template origin. Unknown values are preserved as-is so an
    /// export from a newer build round-trips instead of being flattened.
    #[serde(default)]
    pub preset_id: Option<String>,
    /// v3.19.0: which scope the provider's quota is asked in. Absent in older
    /// exports, where the account scope was the only one.
    #[serde(default)]
    pub query_scope: Option<String>,
    /// v3.10.0: defaults a new key inherits. Never contains an inference key.
    #[serde(default)]
    pub default_key_config: Option<crate::shared_runtime::DefaultKeyConfig>,
    /// v3.10.0: request-shaping adapter for this provider.
    #[serde(default)]
    pub request_adapter: Option<String>,
    /// v3.21.0: gateway `/responses` rectification switch, carried so a
    /// restore keeps either saved preference. Older exports without the flag
    /// do not opt into request rewriting.
    #[serde(default)]
    pub responses_rectifier: bool,
    /// v3.18.0: the account query switch + scheme, so a round-trip reopens
    /// with the same state (including disabled-but-remembered).
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    /// Absent in the oldest exports, which listed providers without keys.
    #[serde(default)]
    pub api_keys: Vec<ExportApiKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportApiKey {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub types: Option<Vec<String>>,
    #[serde(default)]
    pub priority: i32,
    // v3.10.0: the configuration half of a key, so an import does not silently
    // strip a key's endpoint overrides and model mapping. Absent in old files.
    #[serde(default)]
    pub config: Option<serde_json::Value>,
    #[serde(default)]
    pub client_configs: Option<serde_json::Value>,
    #[serde(default)]
    pub model_mapping: Option<String>,
    #[serde(default)]
    pub usage_type: Option<String>,
    #[serde(default)]
    pub usage_url: Option<String>,
    #[serde(default)]
    pub usage_path: Option<String>,
    #[serde(default)]
    pub usage_headers: Option<String>,
    /// v3.11.0: this key's own quota query.
    #[serde(default)]
    pub usage_script: Option<String>,
    /// v3.18.0: this key's quota query switch + scheme.
    #[serde(default)]
    pub query_config: Option<crate::shared_runtime::QueryConfig>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub account_user_id: Option<String>,
    #[serde(default)]
    pub custom_usage_script: Option<String>,
}

// ── Query draft test ──

/// The input of an explicit, unsaved-draft query test.
///
/// Nothing here is persisted: the test sends no entity, writes no cache and
/// stamps no check time. `apiKey` (and the account-only `accessToken` /
/// `userId`) are the draft's own values; the account scope may borrow the
/// provider's lowest-priority enabled key as a fallback when the draft names
/// none, which is exactly what a saved refresh would do.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryTestInput {
    /// `account` or `key`. A key test never reads provider credentials.
    pub scope: String,
    /// The service address the draft would run against.
    pub base_url: String,
    pub script: String,
    pub http_proxy: Option<String>,
    pub api_key: Option<String>,
    pub access_token: Option<String>,
    pub user_id: Option<String>,
    /// Account scope only: an optional saved provider whose parameters may
    /// supply a value the draft does not carry. Never used by the key scope.
    pub provider_id: Option<String>,
}

/// What a draft test answered. Normalised quota fields only — never the raw
/// response, the request headers, or any URL carrying a credential.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryTestResult {
    pub scope: String,
    pub usage: Option<UsageData>,
    pub is_valid: bool,
    pub invalid_message: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOptions {
    pub overwrite: bool,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub include_providers: bool,
    #[serde(default)]
    pub include_api_keys: bool,
    pub include_usage_logs: bool,
    pub include_request_logs: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            include_providers: true,
            include_api_keys: false,
            include_usage_logs: true,
            include_request_logs: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub imported: i32,
    pub skipped: i32,
    pub errors: Vec<String>,
}

// ── Migration ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationCheck {
    pub needed: bool,
    pub electron_db_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationResult {
    pub success: bool,
    pub providers: i32,
    pub api_keys: i32,
    pub projects: i32,
    pub request_logs: i32,
    pub usage_logs: i32,
}

// ── Claude Session ──

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeSession {
    pub session_id: String,
    pub project_path: String,
    pub jsonl_size: u64,
    pub dir_size: u64,
    pub total_size: u64,
    pub last_modified: i64,
    pub message_count: usize,
    pub first_message: Option<String>,
}
