//! Model catalogue discovery shared by the commands and the proxy.
//!
//! This service owns the network implementation (pagination, limits, payload
//! parsing and snapshot conversion). It deliberately does not call into
//! `commands`: a service that depended on a command could not be used by the
//! daemon and would invert the layer direction.

use crate::{
    db::Database,
    models::{ApiKey, Provider},
    shared_runtime::{gateway_connection::GatewayConnection, model_mapping, user_agent},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// What this app calls itself when no User-Agent was chosen for an active
/// catalogue query. Never used to replace a request's inbound User-Agent on
/// plain forwarding.
pub const DEFAULT_MODEL_LIST_USER_AGENT: &str = "cc-use/3.x";

const MAX_CATALOG_PAGES: usize = 10;
const MAX_CATALOG_MODELS: usize = 10_000;
const MAX_CATALOG_PAGE_BYTES: usize = 8 * 1024 * 1024;
const CATALOG_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const CATALOG_PAGE_LIMIT: usize = 1000;

const MAX_RAW_CATALOG_BYTES: usize = 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSnapshot {
    pub catalog: Value,
    pub fetched_at: String,
    #[serde(default)]
    pub from_cache: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

/// IPC shape shared by the provider and gateway model-preview commands. The
/// renderer consumes this as `ClientCatalog`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogResult {
    pub models: Vec<model_mapping::ClientModel>,
    pub from_cache: bool,
    pub fetched_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_models_dev_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models_dev_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models_dev_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_catalog: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_sources: Option<BTreeMap<String, crate::services::models_dev::ModelMetadataSources>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub non_chat_model_ids: Option<Vec<String>>,
}

fn bound_raw_catalog(catalog: &Value) -> Option<Value> {
    if catalog.is_null() {
        return None;
    }
    let serialized = serde_json::to_vec(catalog).ok()?;
    if serialized.len() <= MAX_RAW_CATALOG_BYTES {
        return Some(catalog.clone());
    }
    let mut trimmed = catalog.clone();
    if let Some(obj) = trimmed.as_object_mut() {
        let keys: Vec<&str> = ["data", "models"]
            .into_iter()
            .filter(|k| obj.get(*k).and_then(Value::as_array).is_some())
            .collect();
        if !keys.is_empty() {
            let originals: Vec<(&str, Vec<Value>)> = keys
                .into_iter()
                .map(|k| (k, obj[k].as_array().unwrap().clone()))
                .collect();
            let max_len = originals.iter().map(|(_, v)| v.len()).max().unwrap_or(0);
            let total_count = originals.first().map(|(_, v)| v.len()).unwrap_or(0);
            let mut low = 0usize;
            let mut high = max_len;
            while low < high {
                let mid = (low + high).div_ceil(2);
                for (k, items) in &originals {
                    let take = mid.min(items.len());
                    obj.insert((*k).to_string(), Value::Array(items[..take].to_vec()));
                }
                obj.insert("_truncated".to_string(), Value::Bool(true));
                obj.insert("_totalCount".to_string(), serde_json::json!(total_count));
                let size = serde_json::to_vec(obj)
                    .map(|v| v.len())
                    .unwrap_or(usize::MAX);
                if size <= MAX_RAW_CATALOG_BYTES {
                    low = mid;
                } else {
                    high = mid - 1;
                }
            }
            for (k, items) in &originals {
                let take = low.min(items.len());
                obj.insert((*k).to_string(), Value::Array(items[..take].to_vec()));
            }
            obj.insert("_truncated".to_string(), Value::Bool(true));
            obj.insert("_totalCount".to_string(), serde_json::json!(total_count));
            return Some(trimmed);
        }
    }
    Some(serde_json::json!({
        "_truncated": true,
        "_rawBytes": serialized.len(),
        "_note": "Raw response exceeded 1 MiB display limit"
    }))
}

impl ModelCatalogResult {
    pub fn from_snapshot(snapshot: CatalogSnapshot) -> Self {
        let mut non_chat_ids = Vec::new();
        let models = snapshot.catalog["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let id = entry["id"].as_str()?.to_string();
                if model_mapping::is_non_chat_model_entry(entry) {
                    non_chat_ids.push(id.clone());
                }
                let display_name = entry["display_name"]
                    .as_str()
                    .or_else(|| entry["name"].as_str())
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or(&id)
                    .to_string();
                let meta = model_mapping::extract_model_metadata(entry);
                Some(model_mapping::ClientModel {
                    id,
                    display_name,
                    context_window: meta.context_window,
                    max_output_tokens: meta.max_output_tokens,
                    supports_image: meta.supports_image,
                    supports_reasoning: meta.supports_reasoning,
                    reasoning_efforts: meta.reasoning_efforts,
                    api: meta.api,
                })
            })
            .collect();
        let raw_catalog = bound_raw_catalog(&snapshot.catalog);
        Self {
            models,
            from_cache: snapshot.from_cache,
            fetched_at: snapshot.fetched_at,
            error: snapshot.error,
            matched_models_dev_provider: None,
            endpoint_url: snapshot.endpoint_url,
            http_status: snapshot.http_status,
            models_dev_source: None,
            models_dev_error: None,
            raw_catalog,
            model_sources: None,
            non_chat_model_ids: (!non_chat_ids.is_empty()).then_some(non_chat_ids),
        }
    }

    pub fn from_snapshot_enriched(
        snapshot: CatalogSnapshot,
        index: &crate::services::models_dev::ModelsDevIndex,
        preferred_provider_id: Option<&str>,
    ) -> Self {
        let mut base = Self::from_snapshot(snapshot);
        let (models, sources) = crate::services::models_dev::enrich_client_models_with_sources(
            base.models,
            index,
            preferred_provider_id,
        );
        base.models = models;
        base.matched_models_dev_provider = preferred_provider_id.map(str::to_string);
        base.model_sources = (!sources.is_empty()).then_some(sources);
        base
    }

    pub fn with_models_dev_meta(
        mut self,
        source: crate::services::models_dev::ModelsDevSource,
        error: Option<String>,
    ) -> Self {
        self.models_dev_source = Some(source.as_str().to_string());
        self.models_dev_error = error;
        self
    }
}

fn cache_key(
    provider: &Provider,
    key: &ApiKey,
    kind: &str,
    agent: Option<&str>,
    headers: &BTreeMap<String, String>,
) -> String {
    let route = model_list_upstream_settings(provider, key, Some(kind));
    let identity = serde_json::json!([
        provider.id,
        key.id,
        kind,
        route,
        key.value,
        key.client_configs
            .as_ref()
            .and_then(|configs| configs.get(kind)),
        provider.http_proxy,
        provider.request_headers,
        agent,
        headers
    ])
    .to_string();
    let hash = Sha256::digest(identity.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join("");
    format!("model-catalog-cache.{}.{}.{hash}", key.id, kind)
}

pub async fn provider_catalog(
    db: &Arc<Mutex<Database>>,
    provider: &Provider,
    key: &ApiKey,
    kind: &str,
    prefer_cache: bool,
    request_headers: Option<&axum::http::HeaderMap>,
) -> Result<CatalogSnapshot, String> {
    load_catalog(db, provider, key, kind, prefer_cache, request_headers, true).await
}

/// A draft query can read a matching cache but never persists credentials or
/// replaces the saved route's catalog.
pub async fn preview_catalog(
    db: &Arc<Mutex<Database>>,
    provider: &Provider,
    key: &ApiKey,
    kind: &str,
) -> Result<CatalogSnapshot, String> {
    load_catalog(db, provider, key, kind, false, None, false).await
}

/// Fetch the upstream catalogue for a gateway connection.
///
/// Uses the same header policy as the forwarded request path (gateway auth,
/// provider additive headers, User-Agent priority) instead of any saved
/// `clientConfigs` entry. Read-only: the draft preview never writes the cache.
pub async fn gateway_catalog(
    provider: &Provider,
    connection: &GatewayConnection,
    inbound_headers: Option<&axum::http::HeaderMap>,
) -> Result<CatalogSnapshot, String> {
    let headers = crate::shared_runtime::gateway_connection::build_headers(
        inbound_headers,
        provider,
        connection,
        crate::shared_runtime::gateway_connection::GatewayTraffic::ModelDiscovery,
        Some(DEFAULT_MODEL_LIST_USER_AGENT),
    )?;
    let discovery_path = if connection.auth_scheme
        == crate::shared_runtime::gateway_connection::GatewayAuthScheme::XGoogApiKey
    {
        "/v1beta/models"
    } else {
        "/v1/models"
    };
    let endpoint = crate::shared_runtime::gateway_connection::join_upstream_path(
        &connection.effective_base_url,
        discovery_path,
    )?;
    let pairs = crate::shared_runtime::gateway_connection::header_pairs(&headers);
    let (catalog, status) =
        fetch_catalog_pages(&endpoint, connection.http_proxy.as_deref(), &pairs).await?;
    Ok(CatalogSnapshot {
        catalog,
        fetched_at: chrono::Utc::now().to_rfc3339(),
        from_cache: false,
        error: None,
        endpoint_url: Some(endpoint),
        http_status: Some(status),
    })
}

async fn load_catalog(
    db: &Arc<Mutex<Database>>,
    provider: &Provider,
    key: &ApiKey,
    kind: &str,
    prefer_cache: bool,
    request_headers: Option<&axum::http::HeaderMap>,
    persist: bool,
) -> Result<CatalogSnapshot, String> {
    let request_agent = request_headers
        .and_then(|headers| headers.get("user-agent"))
        .and_then(|value| value.to_str().ok());
    let headers = request_headers
        .into_iter()
        .flat_map(|headers| headers.iter())
        .filter_map(|(name, value)| {
            if matches!(
                name.as_str(),
                "authorization"
                    | "x-api-key"
                    | "x-goog-api-key"
                    | "user-agent"
                    | "host"
                    | "content-length"
                    | "accept-encoding"
                    | "connection"
                    | "transfer-encoding"
                    | "upgrade"
                    | "keep-alive"
                    | "proxy-authorization"
                    | "proxy-authenticate"
                    | "te"
                    | "trailer"
                    | "origin"
                    | "referer"
                    | "cookie"
                    | "access-control-request-method"
                    | "access-control-request-headers"
                    | "access-control-request-private-network"
                    | "x-request-id"
                    | "x-client-request-id"
                    | "traceparent"
                    | "tracestate"
                    | "baggage"
            ) || name.as_str().starts_with("sec-fetch-")
                || name.as_str().starts_with("sec-ch-ua")
            {
                return None;
            }
            Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))
        })
        .collect::<BTreeMap<_, _>>();
    let configured_agent = key
        .client_configs
        .as_ref()
        .and_then(|configs| configs.get(kind))
        .and_then(|config| config.get("proxyUserAgent"))
        .and_then(Value::as_str)
        .filter(|agent| !agent.trim().is_empty());
    let ua = user_agent::validate(configured_agent.or(request_agent))?;
    // SDK diagnostics and ordinary JSON negotiation do not identify another
    // tenant. Keep custom/organisation/beta headers in the cache identity.
    let cache_headers = headers
        .iter()
        .filter(|(name, value)| {
            !name.starts_with("x-stainless-")
                && !matches!(
                    name.as_str(),
                    "accept" | "content-type" | "cache-control" | "pragma"
                )
                && !(name.as_str() == "anthropic-version" && value.as_str() == "2023-06-01")
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect::<BTreeMap<_, _>>();
    let cache_key = cache_key(provider, key, kind, ua.as_deref(), &cache_headers);
    let cached = db
        .lock()
        .map_err(|error| error.to_string())?
        .settings_get_value(&cache_key)
        .map_err(|error| error.to_string())?
        .and_then(|raw| serde_json::from_str::<CatalogSnapshot>(&raw).ok());
    if prefer_cache {
        if let Some(snapshot) = cached.as_ref().filter(|snapshot| {
            chrono::DateTime::parse_from_rfc3339(&snapshot.fetched_at)
                .ok()
                .is_some_and(|time| {
                    (0..300).contains(&chrono::Utc::now().signed_duration_since(time).num_seconds())
                })
        }) {
            return Ok(CatalogSnapshot {
                from_cache: true,
                ..snapshot.clone()
            });
        }
    }
    let (base_url, _) = model_list_upstream_settings(provider, key, Some(kind));
    let fallback_endpoint = build_model_list_endpoint(&base_url).ok();
    match fetch_provider_model_catalog_with_meta(
        provider,
        key,
        Some(kind),
        ua.as_deref(),
        Some(&headers),
    )
    .await
    {
        Ok((catalog, endpoint_url, status)) => {
            let snapshot = CatalogSnapshot {
                catalog,
                fetched_at: chrono::Utc::now().to_rfc3339(),
                from_cache: false,
                error: None,
                endpoint_url: Some(endpoint_url),
                http_status: Some(status),
            };
            if persist {
                let db = db.lock().map_err(|error| error.to_string())?;
                db.settings_set_value(
                    &cache_key,
                    &serde_json::to_string(&snapshot).map_err(|error| error.to_string())?,
                )
                .map_err(|error| error.to_string())?;
            }
            Ok(snapshot)
        }
        Err(error) => cached
            .map(|snapshot| CatalogSnapshot {
                from_cache: true,
                error: Some(error.clone()),
                endpoint_url: snapshot.endpoint_url.or(fallback_endpoint),
                ..snapshot
            })
            .ok_or(error),
    }
}

pub async fn effective_catalog(
    db: &Arc<Mutex<Database>>,
    provider: &Provider,
    key: &ApiKey,
    kind: &str,
    request_headers: Option<&axum::http::HeaderMap>,
) -> Result<CatalogSnapshot, String> {
    effective_catalog_with_profile(db, provider, key, kind, None, request_headers).await
}

/// Synthesize a runtime key view whose `model_mapping` and `client_configs`
/// reflect a `ClientProfile`, so catalog discovery and Desktop sync reuse the
/// exact same battle-tested helpers without duplicating logic.
pub(crate) fn apply_profile_to_key(key: &ApiKey, profile: &crate::models::ClientProfile) -> ApiKey {
    let mut effective = key.clone();
    effective.model_mapping = profile.model_config.clone();
    effective.config = profile.launch_env.clone();
    let kind = model_mapping::client_key(&profile.client_kind);
    let mut cfg_entry = serde_json::Map::new();
    if let Some(conn) = &profile.connection_config {
        if let Some(url) = conn.base_url.as_deref().filter(|s| !s.trim().is_empty()) {
            cfg_entry.insert("baseUrl".to_string(), serde_json::json!(url.trim()));
        }
        if let Some(auth) = conn
            .auth_scheme
            .as_deref()
            .filter(|s| !s.trim().is_empty() && *s != "default")
        {
            cfg_entry.insert("authScheme".to_string(), serde_json::json!(auth.trim()));
        }
        if let Some(ua) = conn.user_agent.as_deref().filter(|s| !s.trim().is_empty()) {
            cfg_entry.insert("proxyUserAgent".to_string(), serde_json::json!(ua.trim()));
        }
    }
    effective.client_configs = if cfg_entry.is_empty() {
        None
    } else {
        Some(serde_json::json!({ kind: serde_json::Value::Object(cfg_entry) }))
    };
    effective
}

const CLAUDE_CODE_TIER_ENV_KEYS: [&str; 4] = [
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
];

fn normalize_tier_model_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped =
        if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case("[1m]") {
            trimmed[..trimmed.len() - 4].trim()
        } else {
            trimmed
        };
    if stripped.is_empty() {
        None
    } else {
        Some(stripped.to_string())
    }
}

/// Collect the base model IDs already assigned to Claude Code's four family
/// tier env vars (`OPUS` / `SONNET` / `HAIKU` / `FABLE`) after merging global
/// config and per-profile/per-key launch env.
pub fn claude_code_tier_model_ids(
    global_config: Option<&Value>,
    local_env: Option<&Value>,
) -> std::collections::HashSet<String> {
    let mut ids = std::collections::HashSet::new();
    for env_key in CLAUDE_CODE_TIER_ENV_KEYS {
        let effective = match local_env.and_then(|obj| obj.get(env_key)) {
            Some(Value::Null) => None,
            Some(val) => Some(val),
            None => global_config.and_then(|obj| obj.get(env_key)),
        };
        if let Some(model) = effective
            .and_then(Value::as_str)
            .and_then(normalize_tier_model_id)
        {
            ids.insert(model);
        }
    }
    ids
}

/// Whether the provider's saved model catalog contains at least one model that
/// is not already covered by Claude Code's four family tier env vars.
pub fn claude_code_has_extra_discovery_models(
    saved_models: &[model_mapping::ClientModel],
    tier_models: &std::collections::HashSet<String>,
) -> bool {
    saved_models.iter().any(|model| {
        let id = model.id.trim();
        if id.is_empty() {
            return false;
        }
        let alias = format!("claude-{id}");
        !tier_models.contains(id) && !tier_models.contains(&alias)
    })
}

pub async fn effective_catalog_with_profile(
    db: &Arc<Mutex<Database>>,
    provider: &Provider,
    key: &ApiKey,
    kind: &str,
    profile: Option<&crate::models::ClientProfile>,
    _request_headers: Option<&axum::http::HeaderMap>,
) -> Result<CatalogSnapshot, String> {
    let effective_key;
    let target_key = if let Some(p) = profile {
        effective_key = apply_profile_to_key(key, p);
        &effective_key
    } else {
        key
    };
    let alias_key = match profile {
        Some(p) => model_mapping::alias_table_key_for_profile(&p.id),
        None => model_mapping::alias_table_key(&key.id, kind),
    };
    let mapping = target_key.model_mapping.as_deref();

    let (saved_catalog, global_claude_config, saved_models_dev_pref) = {
        let guard = db.lock().map_err(|error| error.to_string())?;
        let saved = guard.provider_model_catalog_get(&provider.id)?;
        let global_cfg = if model_mapping::client_key(kind) == "claude_code" {
            guard.settings_get().ok().and_then(|s| s.claude_config)
        } else {
            None
        };
        let pref = crate::services::models_dev::get_provider_preference(&guard, &provider.id)
            .ok()
            .flatten();
        (saved, global_cfg, pref)
    };

    let effective_models = if let Some(index) = crate::services::models_dev::cached_index_sync() {
        let preferred = crate::services::models_dev::resolve_provider_id(
            &index,
            provider,
            saved_models_dev_pref.as_deref(),
        );
        crate::services::models_dev::enrich_client_models(
            saved_catalog.models,
            &index,
            preferred.as_deref(),
        )
    } else {
        saved_catalog.models
    };

    let excluded_tiers = if model_mapping::client_key(kind) == "claude_code" {
        claude_code_tier_model_ids(global_claude_config.as_ref(), target_key.config.as_ref())
    } else {
        std::collections::HashSet::new()
    };

    let (catalog, aliases) = model_mapping::effective_catalog_from_saved_models(
        mapping,
        kind,
        &effective_models,
        &excluded_tiers,
    );
    persist_aliases_by_key(db, &alias_key, &aliases)?;
    Ok(CatalogSnapshot {
        catalog,
        fetched_at: saved_catalog
            .updated_at
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
        from_cache: false,
        error: None,
        endpoint_url: None,
        http_status: None,
    })
}

/// The alias table is written whenever the served catalog is generated, so the
/// request path can decode a picked id without re-deriving the whole list.
fn persist_aliases_by_key(
    db: &Arc<Mutex<Database>>,
    settings_key: &str,
    aliases: &model_mapping::AliasTable,
) -> Result<(), String> {
    let guard = db.lock().map_err(|error| error.to_string())?;
    if aliases.is_empty() {
        guard
            .settings_delete_value(settings_key)
            .map_err(|error| error.to_string())?;
        return Ok(());
    }
    let value = serde_json::to_string(aliases).map_err(|error| error.to_string())?;
    guard
        .settings_set_value(settings_key, &value)
        .map_err(|error| error.to_string())
}

/// Fetch the real model ids exposed by a provider. Passing a client kind makes
/// sure multi-client keys use that client's base URL and auth settings instead
/// of whichever type happens to be first in the stored array.
///
/// `user_agent` arrives already validated; it replaces the default rather than
/// joining it, because a gateway that answers only known clients is matching
/// the whole value.
pub(crate) async fn fetch_provider_model_catalog_with_meta(
    provider: &Provider,
    api_key: &ApiKey,
    client_kind: Option<&str>,
    user_agent: Option<&str>,
    request_headers: Option<&BTreeMap<String, String>>,
) -> Result<(Value, String, u16), String> {
    let (base_url, auth_scheme) = model_list_upstream_settings(provider, api_key, client_kind);
    let endpoint = build_model_list_endpoint(&base_url)?;

    let mut pairs = vec![(
        "User-Agent".to_string(),
        user_agent
            .unwrap_or(DEFAULT_MODEL_LIST_USER_AGENT)
            .to_string(),
    )];
    let mut extra_headers = request_headers.cloned().unwrap_or_default();
    for (name, value) in
        crate::shared_runtime::request_headers::parse(provider.request_headers.as_deref())
    {
        if !matches!(
            name.to_ascii_lowercase().as_str(),
            "authorization"
                | "x-api-key"
                | "x-goog-api-key"
                | "user-agent"
                | "host"
                | "content-length"
        ) {
            extra_headers
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| {
                    crate::shared_runtime::request_headers::resolve(&value, &base_url)
                });
        }
    }
    let kind = client_kind.or_else(|| api_key.types.first().map(String::as_str));
    if matches!(kind, Some("claude" | "claude_code" | "claude_desktop")) {
        extra_headers
            .entry("anthropic-version".into())
            .or_insert_with(|| "2023-06-01".into());
    }
    for (name, value) in extra_headers {
        pairs.push((name, value));
    }
    match auth_scheme.as_str() {
        "bearer" => pairs.push((
            "Authorization".to_string(),
            format!("Bearer {}", api_key.value),
        )),
        "x-api-key" => pairs.push(("x-api-key".to_string(), api_key.value.clone())),
        "none" => {}
        _ => return Err("Unsupported authentication scheme".to_string()),
    }

    let (catalog, status) =
        fetch_catalog_pages(&endpoint, provider.http_proxy.as_deref(), &pairs).await?;
    Ok((catalog, endpoint, status))
}

pub(crate) async fn fetch_provider_model_catalog(
    provider: &Provider,
    api_key: &ApiKey,
    client_kind: Option<&str>,
    user_agent: Option<&str>,
    request_headers: Option<&BTreeMap<String, String>>,
) -> Result<Value, String> {
    let (catalog, _, _) = fetch_provider_model_catalog_with_meta(
        provider,
        api_key,
        client_kind,
        user_agent,
        request_headers,
    )
    .await?;
    Ok(catalog)
}

pub(crate) async fn fetch_provider_model_ids(
    provider: &Provider,
    api_key: &ApiKey,
    client_kind: Option<&str>,
    user_agent: Option<&str>,
) -> Result<Vec<String>, String> {
    let catalog =
        fetch_provider_model_catalog(provider, api_key, client_kind, user_agent, None).await?;
    let mut ids = catalog["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["id"].as_str().map(str::to_string))
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// Read every page of an OpenAI-style `/models` response.
///
/// Caps are part of the contract: 10 pages, 10,000 models, 8 MiB per page and a
/// 15 second request timeout. An empty `data` array is a valid empty catalogue,
/// not a failure; only a missing `data` array (or an unreadable/invalid
/// payload) is an error. IDs are de-duplicated across pages.
async fn fetch_catalog_pages(
    endpoint: &str,
    http_proxy: Option<&str>,
    headers: &[(String, String)],
) -> Result<(Value, u16), String> {
    let client = crate::services::http_client::outbound_client_builder_for_proxy(http_proxy)?
        .timeout(CATALOG_REQUEST_TIMEOUT)
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;

    let mut entries: Vec<Value> = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    let mut cursor: Option<String> = None;
    let mut cursors = std::collections::HashSet::new();
    for _ in 0..MAX_CATALOG_PAGES {
        let mut request = client
            .get(endpoint)
            .query(&[("limit", CATALOG_PAGE_LIMIT.to_string())]);
        if let Some(cursor) = &cursor {
            request = request.query(&[("after_id", cursor)]);
        }
        for (name, value) in headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let mut response = request
            .send()
            .await
            .map_err(|error| format!("Failed to fetch models: {error}"))?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            return Err(format!("Model discovery returned {}", response.status()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| format!("Failed to read model catalog: {error}"))?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_CATALOG_PAGE_BYTES {
                return Err("供应商模型目录超出大小限制".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let body: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Failed to parse model catalog: {error}"))?;
        let is_gemini_endpoint = endpoint.contains("/v1beta")
            || endpoint.contains("/v1alpha")
            || headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("x-goog-api-key"));
        let is_alt_models_shape = body.get("data").and_then(|v| v.as_array()).is_none()
            && body
                .get("models")
                .and_then(|v| v.as_array())
                .is_some_and(|arr| {
                    is_gemini_endpoint
                        || arr
                            .iter()
                            .any(|m| m.get("slug").is_some() || m.get("id").is_some())
                });
        if is_alt_models_shape {
            let models_arr = body["models"].as_array().expect("checked above");
            if entries.len().saturating_add(models_arr.len()) > MAX_CATALOG_MODELS {
                return Err("供应商模型目录超出模型数量限制".into());
            }
            if is_gemini_endpoint {
                for model in models_arr {
                    let raw_name = model["name"].as_str().unwrap_or("");
                    let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
                    if id.is_empty() || !seen_ids.insert(id.to_string()) {
                        continue;
                    }
                    let mut item = model.clone();
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("id".into(), Value::String(id.to_string()));
                        if !obj.contains_key("display_name") {
                            obj.insert(
                                "display_name".into(),
                                Value::String(
                                    model["displayName"].as_str().unwrap_or(id).to_string(),
                                ),
                            );
                        }
                        obj.entry("api".to_string())
                            .or_insert_with(|| Value::String("google-generative-ai".to_string()));
                    }
                    entries.push(item);
                }
            } else {
                // Codex / Zhipu style `{ models: [{ slug, id, ... }] }` catalog shape.
                for model in models_arr {
                    let id = model["slug"]
                        .as_str()
                        .or_else(|| model["id"].as_str())
                        .or_else(|| {
                            model["name"]
                                .as_str()
                                .and_then(|n| n.strip_prefix("models/"))
                        })
                        .map(str::trim)
                        .unwrap_or("");
                    if id.is_empty() || !seen_ids.insert(id.to_string()) {
                        continue;
                    }
                    let mut item = model.clone();
                    if let Some(obj) = item.as_object_mut() {
                        let has_valid_id = obj
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty());
                        if !has_valid_id {
                            obj.insert("id".to_string(), Value::String(id.to_string()));
                        }
                    }
                    entries.push(item);
                }
            }
            let mut result = body;
            result["data"] = Value::Array(entries);
            result["has_more"] = Value::Bool(false);
            return Ok((result, status));
        }
        let models = body["data"]
            .as_array()
            .ok_or("供应商模型目录缺少 data 数组")?;
        if entries.len().saturating_add(models.len()) > MAX_CATALOG_MODELS {
            return Err("供应商模型目录超出模型数量限制".into());
        }
        for model in models {
            let Some(id) = model["id"].as_str().filter(|id| !id.trim().is_empty()) else {
                continue;
            };
            if seen_ids.insert(id.to_string()) {
                entries.push(model.clone());
            }
        }
        if body["has_more"].as_bool() != Some(true) {
            let mut result = body;
            result["data"] = Value::Array(entries);
            result["has_more"] = Value::Bool(false);
            return Ok((result, status));
        }
        let next = body["last_id"]
            .as_str()
            .or_else(|| models.last().and_then(|model| model["id"].as_str()))
            .filter(|id| !id.is_empty())
            .ok_or("供应商分页模型目录缺少游标")?
            .to_string();
        if !cursors.insert(next.clone()) {
            return Err("供应商模型目录分页重复".to_string());
        }
        cursor = Some(next);
    }
    Err("供应商模型目录超出分页读取限制".to_string())
}

pub(crate) fn model_list_upstream_settings(
    provider: &Provider,
    api_key: &ApiKey,
    requested_client_kind: Option<&str>,
) -> (String, String) {
    let client_kind = requested_client_kind.unwrap_or_else(|| {
        api_key
            .types
            .first()
            .map(String::as_str)
            .unwrap_or("claude_code")
    });
    let client_config = api_key
        .client_configs
        .as_ref()
        .and_then(|configs| configs.get(client_kind));
    let base_url = client_config
        .and_then(|config| config.get("baseUrl"))
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&provider.base_url)
        .to_string();
    let auth_scheme = client_config
        .and_then(|config| config.get("authScheme"))
        .and_then(|value| value.as_str())
        .filter(|value| matches!(*value, "bearer" | "x-api-key" | "none"))
        .unwrap_or_else(|| match client_kind {
            "codex" | "grok" => "bearer",
            _ => "x-api-key",
        })
        .to_string();

    (base_url, auth_scheme)
}

/// Add a single `/v1/models` to a saved provider/client Base URL without
/// duplicating an existing `/v1`. Built-in client behaviour is pinned by
/// `model_list_upstream_settings`; the gateway path uses
/// `shared_runtime::gateway_connection::join_upstream_path` instead.
pub(crate) fn build_model_list_endpoint(base_url: &str) -> Result<String, String> {
    let base_url = base_url.trim().trim_end_matches('/');
    let parsed = url::Url::parse(base_url).map_err(|_| "Invalid provider base URL".to_string())?;
    if parsed.host_str().is_none() {
        return Err("Invalid provider base URL".to_string());
    }

    if parsed.path().ends_with("/v1") {
        Ok(format!("{}/models", base_url))
    } else {
        Ok(format!("{}/v1/models", base_url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_provider() -> Provider {
        Provider {
            query_config: None,
            request_headers: None,
            wallet_balance_script: None,
            id: "provider-1".to_string(),
            name: "Provider".to_string(),
            base_url: "https://provider.example.com/v1".to_string(),
            http_proxy: None,
            website: None,
            remark: None,
            token: None,
            icon: None,
            wallet_balance_type: "none".to_string(),
            wallet_balance_url: None,
            wallet_balance_path: None,
            wallet_balance_headers: None,
            wallet_balance_user_id: None,
            cached_wallet_balance: None,
            cached_wallet_balance_currency: None,
            last_balance_checked_at: None,
            usage_type: "none".to_string(),
            usage_url: None,
            usage_path: None,
            usage_headers: None,
            cached_usage: None,
            last_usage_checked_at: None,
            is_active: true,
            sort_order: 0,
            preset_id: "custom".to_string(),
            query_scope: "account".to_string(),
            default_key_config: None,
            request_adapter: "none".to_string(),
            responses_rectifier: true,
        }
    }

    fn test_key(client_kind: &str, client_configs: Option<serde_json::Value>) -> ApiKey {
        ApiKey {
            query_config: None,
            usage_script: None,
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            alias: None,
            value: "sk-test".to_string(),
            types: vec![client_kind.to_string()],
            priority: 0,
            is_exhausted: false,
            is_active: true,
            config: None,
            usage_type: "none".to_string(),
            usage_url: None,
            usage_path: None,
            usage_headers: None,
            cached_usage: None,
            last_usage_checked_at: None,
            model_mapping: None,
            client_configs,
            access_token: None,
            account_user_id: None,
            custom_usage_script: None,
        }
    }

    #[test]
    fn model_list_uses_selected_keys_upstream_settings() {
        let provider = test_provider();
        let key = test_key(
            "claude_code",
            Some(serde_json::json!({
                "claude_code": {
                    "baseUrl": "https://key.example.com/api/v1",
                    "authScheme": "bearer"
                }
            })),
        );

        assert_eq!(
            model_list_upstream_settings(&provider, &key, None),
            (
                "https://key.example.com/api/v1".to_string(),
                "bearer".to_string()
            )
        );
    }

    #[test]
    fn model_list_uses_clients_default_auth_when_key_has_no_override() {
        let provider = test_provider();

        assert_eq!(
            model_list_upstream_settings(&provider, &test_key("claude_code", None), None).1,
            "x-api-key"
        );
        assert_eq!(
            model_list_upstream_settings(&provider, &test_key("codex", None), None).1,
            "bearer"
        );
    }

    #[test]
    fn requested_client_kind_wins_for_multi_client_keys() {
        let provider = test_provider();
        let mut key = test_key("claude_code", None);
        key.types.push("codex".to_string());
        key.client_configs = Some(serde_json::json!({
            "claude_code": {
                "baseUrl": "https://anthropic.example.com",
                "authScheme": "x-api-key"
            },
            "codex": {
                "baseUrl": "https://responses.example.com/v1",
                "authScheme": "bearer"
            }
        }));

        assert_eq!(
            model_list_upstream_settings(&provider, &key, Some("codex")),
            (
                "https://responses.example.com/v1".to_string(),
                "bearer".to_string()
            )
        );
    }

    #[test]
    fn model_list_endpoint_does_not_duplicate_v1() {
        assert_eq!(
            build_model_list_endpoint("https://example.com").unwrap(),
            "https://example.com/v1/models"
        );
        assert_eq!(
            build_model_list_endpoint("https://example.com/v1").unwrap(),
            "https://example.com/v1/models"
        );
        assert_eq!(
            build_model_list_endpoint("https://example.com/api/v1/").unwrap(),
            "https://example.com/api/v1/models"
        );
    }

    #[test]
    fn catalog_result_maps_models_and_keeps_the_existing_shape() {
        let snapshot = CatalogSnapshot {
            catalog: serde_json::json!({
                "data": [
                    {"id": "m1", "name": "Hy4 flash Free", "limit": {"context": 1048576, "output": 65536}},
                    {"id": "m2", "display_name": "Model 2", "supports1m": true, "context_length": 200000, "top_provider": {"max_completion_tokens": 32768}},
                    {"display_name": "no id"}
                ]
            }),
            fetched_at: "2026-10-28T00:00:00Z".to_string(),
            from_cache: false,
            error: None,
            endpoint_url: None,
            http_status: None,
        };
        let result = ModelCatalogResult::from_snapshot(snapshot);
        assert_eq!(result.models.len(), 2);
        assert_eq!(result.models[0].display_name, "Hy4 flash Free");
        assert_eq!(result.models[0].context_window, Some(1_048_576));
        assert_eq!(result.models[0].max_output_tokens, Some(65_536));
        assert!(result.models[0].is_1m_context());
        assert_eq!(result.models[1].id, "m2");
        assert_eq!(result.models[1].display_name, "Model 2");
        assert_eq!(result.models[1].context_window, Some(200_000));
        assert_eq!(result.models[1].max_output_tokens, Some(32_768));
        assert!(!result.from_cache);
        let serialized = serde_json::to_value(&result).unwrap();
        assert!(serialized.get("fetchedAt").is_some());
        assert!(serialized.get("fromCache").is_some());
        assert!(
            serialized.get("error").is_none(),
            "error is omitted when absent, matching ClientCatalog"
        );
    }
}
