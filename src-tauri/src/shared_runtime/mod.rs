pub mod account_scripts;
pub mod gateway_connection;
pub mod gateway_model_policy;
pub mod launch_preview;
pub mod management_token;
pub mod model_mapping;
pub mod network;
pub mod project_session;
pub mod provider_presets;
pub mod query_schemes;
pub mod request_headers;
pub mod route_plan;
pub mod session_token;
pub mod upstream_routing;
pub mod user_agent;

pub use launch_preview::{
    apply_auto_mode_launch_env, resolve_launch_preview_from_configs, EnvObject,
    TerminalLaunchPreview,
};
pub use management_token::{
    ensure_management_token, read_management_token, validate_management_token, ManagementTokenPaths,
};
pub use network::{
    collect_lan_addresses, default_listen_scope_string, is_lan_scope, lan_info,
    normalize_listen_scope, proxy_bind_address, LanCandidate, LISTEN_SCOPE_LAN,
    LISTEN_SCOPE_LOOPBACK,
};
pub use project_session::{
    plan_project_session, ExistingProjectSession, PlanProjectSessionError, ProjectSessionContext,
    ProjectSessionOverrides, ProjectSessionPlan,
};
pub use provider_presets::{
    apply_preset_defaults, default_preset_id, default_query_scope_string,
    is_supported_request_adapter, normalize_request_adapter, parse_default_key_config,
    provider_preset, provider_presets, query_scope_for_preset, serialize_default_key_config,
    DefaultKeyConfig, ProviderPreset, ADAPTER_NONE, PRESET_BILIBILI_TRANSLATE, PRESET_COMMAND_CODE,
    PRESET_CUSTOM, PRESET_DEEPSEEK, PRESET_NEWAPI, PRESET_OPENCODE_GO,
};
pub use query_schemes::{
    account_schemes, account_target_urls, effective_query_config, key_schemes, legacy_query_config,
    parse_query_config, recognise_account_scheme, recognise_key_scheme, scheme_for,
    scheme_infos_for_scope, scheme_script, serialize_query_config, CredentialRequirement,
    QueryConfig, QueryScheme, QuerySchemeInfo, KEY_QUERY_ACCOUNT_TARGET_MESSAGE,
    SCHEME_COMMAND_CODE_KEY, SCHEME_CUSTOM, SCHEME_DEEPSEEK_ACCOUNT, SCHEME_NEWAPI_ACCOUNT,
    SCHEME_NEWAPI_KEY, SCHEME_OPENCODE_GO_KEY, SCOPE_ACCOUNT, SCOPE_KEY,
};
pub use route_plan::{
    classify_request_auth, classify_request_auth_with_style, decide_route_plan, RequestAuth,
    RoutePlan,
};
pub use session_token::{
    extract_session_token, extract_session_token_with_style, is_session_token, new_session_token,
    strip_query_param, InboundAuthStyle, CODEX_COEXIST_MODELS_SETTING_KEY,
    CODEX_SESSION_TOKEN_SETTING_KEY, CODEX_TAKEOVER_MODE_SETTING_KEY, SESSION_TOKEN_PREFIX,
};
pub use upstream_routing::{infer_upstream_family_from_path, UpstreamFamily};

/// Adapter ids. `none` means the request crosses unchanged beyond routing.
pub const ADAPTER_NONE_ID: &str = "none";

/// Adapter every provider starts with, and what an empty value means.
pub fn default_request_adapter() -> &'static str {
    ADAPTER_NONE_ID
}

/// Same value, owned, for `#[serde(default = ...)]` on a `String` field.
pub fn default_request_adapter_string() -> String {
    ADAPTER_NONE_ID.to_string()
}
