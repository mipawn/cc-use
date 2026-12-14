use crate::db::Database;
use crate::models::{ApiKey, CreateProviderInput, Provider, UpdateProviderInput};
use std::sync::{Arc, Mutex};
use tauri::State;

/// The catalogue IPC shape lives with the service that produces it so the
/// gateway preview command can return the same object without depending on
/// this module.
pub use crate::services::model_catalog::ModelCatalogResult;

#[tauri::command]
pub fn provider_list(db: State<'_, Arc<Mutex<Database>>>) -> Result<Vec<Provider>, String> {
    let db = db.lock().map_err(|e| e.to_string())?;
    db.provider_list().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn provider_get(
    db: State<'_, Arc<Mutex<Database>>>,
    id: String,
) -> Result<Option<Provider>, String> {
    let db = db.lock().map_err(|e| e.to_string())?;
    db.provider_get(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn provider_create(
    db: State<'_, Arc<Mutex<Database>>>,
    input: CreateProviderInput,
) -> Result<Provider, String> {
    if let Some(adapter) = input.request_adapter.as_deref() {
        if !crate::shared_runtime::is_supported_request_adapter(adapter) {
            return Err(format!("Unsupported request adapter: {}", adapter));
        }
    }
    let db = db.lock().map_err(|e| e.to_string())?;
    // Merge the preset template with whatever the caller supplied, so a create
    // that skipped the advanced sections still stores a complete configuration.
    let input = crate::shared_runtime::apply_preset_defaults(input);
    db.provider_create(&input).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn provider_update(
    db: State<'_, Arc<Mutex<Database>>>,
    input: UpdateProviderInput,
) -> Result<Provider, String> {
    if let Some(adapter) = input.request_adapter.as_deref() {
        if !crate::shared_runtime::is_supported_request_adapter(adapter) {
            return Err(format!("Unsupported request adapter: {}", adapter));
        }
    }
    let db = db.lock().map_err(|e| e.to_string())?;
    db.provider_update(&input).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn provider_delete(db: State<'_, Arc<Mutex<Database>>>, id: String) -> Result<(), String> {
    let db = db.lock().map_err(|e| e.to_string())?;
    db.provider_delete(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn provider_reorder(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_ids: Vec<String>,
) -> Result<Vec<Provider>, String> {
    let db = db.lock().map_err(|e| e.to_string())?;
    db.provider_reorder(&provider_ids)
        .map_err(|e| e.to_string())
}

/// The preset catalogue the "add provider" flow fills from. Read-only: presets
/// are code, not user data, and are never mutated by the UI.
#[tauri::command]
pub fn provider_preset_list() -> Vec<crate::shared_runtime::ProviderPreset> {
    crate::shared_runtime::provider_presets()
}

#[tauri::command]
pub async fn provider_model_list(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
    api_key_id: String,
    user_agent: Option<String>,
    client_kind: Option<String>,
) -> Result<Vec<String>, String> {
    let (provider, api_key) = {
        let db = db.lock().map_err(|e| e.to_string())?;
        let provider = db
            .provider_get(&provider_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Provider not found".to_string())?;
        let api_key = db
            .api_key_list(&provider_id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|key| key.id == api_key_id)
            .ok_or_else(|| "API key does not belong to this provider".to_string())?;
        (provider, api_key)
    };

    // Refused here, where the dialog can show it, rather than turning into a
    // request that fails later for a reason that names something else.
    let user_agent = crate::shared_runtime::user_agent::validate(user_agent.as_deref())?;

    let client_kind = client_kind
        .as_deref()
        .or_else(|| preferred_model_list_client_kind(&api_key));
    crate::services::model_catalog::fetch_provider_model_ids(
        &provider,
        &api_key,
        client_kind,
        user_agent.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn provider_model_catalog(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
    api_key_id: String,
    client_kind: String,
) -> Result<ModelCatalogResult, String> {
    if !matches!(
        client_kind.as_str(),
        "claude_code" | "claude_desktop" | "codex" | "grok"
    ) {
        return Err("不支持的启动台".into());
    }
    let (provider, key, saved_pref) = {
        let db = db.lock().map_err(|error| error.to_string())?;
        let provider = db
            .provider_get(&provider_id)
            .map_err(|error| error.to_string())?
            .ok_or("供应商不存在")?;
        let key = db
            .api_key_get(&api_key_id)
            .map_err(|error| error.to_string())?
            .ok_or("密钥不存在")?;
        if key.provider_id != provider_id
            || !key.types.iter().any(|kind| {
                kind == &client_kind || kind == "claude" && client_kind == "claude_code"
            })
        {
            return Err("密钥不支持所选启动台".into());
        }
        let pref = crate::services::models_dev::get_provider_preference(&db, &provider.id)
            .ok()
            .flatten();
        (provider, key, pref)
    };
    let (catalog_res, models_dev_res) = tokio::join!(
        crate::services::model_catalog::provider_catalog(
            db.inner(),
            &provider,
            &key,
            &client_kind,
            false,
            None,
        ),
        crate::services::models_dev::fetch_index(provider.http_proxy.as_deref())
    );
    let snapshot = catalog_res?;
    let preferred = crate::services::models_dev::resolve_provider_id(
        &models_dev_res.index,
        &provider,
        saved_pref.as_deref(),
    );
    Ok(ModelCatalogResult::from_snapshot_enriched(
        snapshot,
        &models_dev_res.index,
        preferred.as_deref(),
    )
    .with_models_dev_meta(models_dev_res.source, models_dev_res.error))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogPreviewInput {
    provider_id: String,
    api_key_id: Option<String>,
    key_value: String,
    client_kind: String,
    client_configs: Option<serde_json::Value>,
    user_agent: Option<String>,
}

#[tauri::command]
pub async fn provider_model_catalog_preview(
    db: State<'_, Arc<Mutex<Database>>>,
    input: ModelCatalogPreviewInput,
) -> Result<ModelCatalogResult, String> {
    if !matches!(
        input.client_kind.as_str(),
        "claude_code" | "claude_desktop" | "codex" | "grok"
    ) {
        return Err("Unsupported launchpad".into());
    }
    if input.key_value.trim().is_empty() {
        return Err("Enter an API key before querying models".into());
    }
    let (provider, saved_pref) = {
        let db = db.lock().map_err(|error| error.to_string())?;
        let provider = db
            .provider_get(&input.provider_id)
            .map_err(|error| error.to_string())?
            .ok_or("Provider not found")?;
        if let Some(id) = input.api_key_id.as_deref() {
            let key = db
                .api_key_get(id)
                .map_err(|error| error.to_string())?
                .ok_or("API key not found")?;
            if key.provider_id != input.provider_id {
                return Err("API key does not belong to this provider".into());
            }
        }
        let pref = crate::services::models_dev::get_provider_preference(&db, &provider.id)
            .ok()
            .flatten();
        (provider, pref)
    };
    let mut client_configs = input.client_configs;
    if let Some(raw) = input.user_agent.as_deref() {
        let ua = crate::shared_runtime::user_agent::validate(Some(raw))?;
        let configs = client_configs.get_or_insert_with(|| serde_json::json!({}));
        let configs = configs
            .as_object_mut()
            .ok_or("Invalid client connections")?;
        let config = configs
            .entry(input.client_kind.clone())
            .or_insert_with(|| serde_json::json!({}));
        let config = config.as_object_mut().ok_or("Invalid client connection")?;
        if let Some(ua) = ua {
            config.insert("proxyUserAgent".into(), serde_json::json!(ua));
        } else {
            config.remove("proxyUserAgent");
        }
    }
    let key = ApiKey {
        id: input.api_key_id.unwrap_or_else(|| "__preview__".into()),
        provider_id: input.provider_id,
        alias: None,
        value: input.key_value,
        types: vec![input.client_kind.clone()],
        priority: 0,
        is_exhausted: false,
        is_active: true,
        config: None,
        usage_type: "none".into(),
        usage_url: None,
        usage_path: None,
        usage_headers: None,
        cached_usage: None,
        last_usage_checked_at: None,
        model_mapping: None,
        client_configs,
        usage_script: None,
        query_config: None,
        access_token: None,
        account_user_id: None,
        custom_usage_script: None,
    };
    let (catalog_res, models_dev_res) = tokio::join!(
        crate::services::model_catalog::preview_catalog(
            db.inner(),
            &provider,
            &key,
            &input.client_kind,
        ),
        crate::services::models_dev::fetch_index(provider.http_proxy.as_deref())
    );
    let snapshot = catalog_res?;
    let preferred = crate::services::models_dev::resolve_provider_id(
        &models_dev_res.index,
        &provider,
        saved_pref.as_deref(),
    );
    Ok(ModelCatalogResult::from_snapshot_enriched(
        snapshot,
        &models_dev_res.index,
        preferred.as_deref(),
    )
    .with_models_dev_meta(models_dev_res.source, models_dev_res.error))
}

/// The shared model-list dialog has no client selector. For a multi-client key,
/// prefer an OpenAI-compatible route because Anthropic-compatible base URLs do
/// not generally expose `GET /models`.
fn preferred_model_list_client_kind(api_key: &ApiKey) -> Option<&str> {
    ["codex", "grok"]
        .into_iter()
        .find(|kind| api_key.types.iter().any(|value| value == kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(client_kind: &str) -> ApiKey {
        ApiKey {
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
            client_configs: None,
            query_config: None,
            access_token: None,
            account_user_id: None,
            custom_usage_script: None,
        }
    }

    #[test]
    fn shared_model_list_prefers_codex_for_multi_client_keys() {
        let mut key = test_key("claude_code");
        key.types.push("codex".to_string());

        assert_eq!(preferred_model_list_client_kind(&key), Some("codex"));
    }

    #[test]
    fn shared_model_list_keeps_claude_only_keys_on_their_default_route() {
        let key = test_key("claude_code");

        assert_eq!(preferred_model_list_client_kind(&key), None);
    }
}

#[tauri::command]
pub fn provider_model_catalog_get(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
) -> Result<crate::models::ProviderModelCatalog, String> {
    db.lock()
        .map_err(|_| "Database lock failed")?
        .provider_model_catalog_get(&provider_id)
}

#[tauri::command]
pub fn provider_model_catalog_save(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
    models: Vec<crate::shared_runtime::model_mapping::ClientModel>,
    revision: i64,
) -> Result<crate::models::ProviderModelCatalog, String> {
    let db = db.lock().map_err(|_| "Database lock failed")?;
    let saved = db.provider_model_catalog_save(&provider_id, &models, revision)?;
    // Keep any taken-over Claude Desktop menu labels / 1M flags aligned with
    // the provider catalog; sync failures are tracked independently.
    let _ = crate::commands::claude_desktop_config::refresh_taken_over_profile_after_key_edit(&db);
    Ok(saved)
}

pub fn provider_model_catalog_query_config_save_inner(
    db: &Database,
    provider_id: &str,
    query_config: Option<&crate::models::ProviderModelQueryConfig>,
) -> Result<Option<crate::models::ProviderModelQueryConfig>, String> {
    db.provider_model_catalog_query_config_save(provider_id, query_config)
}

#[tauri::command]
pub fn provider_model_catalog_query_config_save(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
    query_config: Option<crate::models::ProviderModelQueryConfig>,
) -> Result<Option<crate::models::ProviderModelQueryConfig>, String> {
    let db = db.lock().map_err(|_| "Database lock failed")?;
    provider_model_catalog_query_config_save_inner(&db, &provider_id, query_config.as_ref())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelCatalogQueryInput {
    pub provider_id: String,
    pub api_key_id: String,
    pub connection_config: crate::models::GatewayConnectionConfig,
    #[serde(default)]
    pub models_dev_provider_id: Option<String>,
}

pub async fn provider_model_catalog_query_inner(
    db: &Arc<Mutex<Database>>,
    input: ProviderModelCatalogQueryInput,
) -> Result<ModelCatalogResult, String> {
    let (provider, key, saved_pref) = {
        let db = db.lock().map_err(|_| "Database lock failed")?;
        let provider = db
            .provider_get(&input.provider_id)
            .map_err(|_| "Cannot read provider")?
            .ok_or("Provider not found")?;
        let key = db
            .api_key_get(&input.api_key_id)
            .map_err(|_| "Cannot read API key")?
            .ok_or("API key not found")?;
        if key.provider_id != provider.id {
            return Err("API key does not belong to this provider".into());
        }
        if !provider.is_active {
            return Err("Provider is disabled".into());
        }
        if !key.is_active {
            return Err("API key is disabled".into());
        }
        if key.is_exhausted {
            return Err("API key is exhausted".into());
        }
        let pref = crate::services::models_dev::get_provider_preference(&db, &provider.id)
            .ok()
            .flatten();
        (provider, key, pref)
    };
    let connection = crate::shared_runtime::gateway_connection::resolve(
        &provider,
        &key,
        Some(&input.connection_config),
    )?;
    let proxy = connection
        .http_proxy
        .as_deref()
        .or(provider.http_proxy.as_deref());
    let (catalog_res, models_dev_res) = tokio::join!(
        crate::services::model_catalog::gateway_catalog(&provider, &connection, None),
        crate::services::models_dev::fetch_index(proxy)
    );
    let snapshot = catalog_res?;
    if let Ok(normalized_cfg) =
        crate::shared_runtime::gateway_connection::normalize_config(Some(&input.connection_config))
    {
        let query_config = crate::models::ProviderModelQueryConfig {
            api_key_id: Some(key.id.clone()),
            base_url: normalized_cfg.base_url,
            auth_scheme: normalized_cfg.auth_scheme,
            user_agent: normalized_cfg.user_agent,
        };
        if let Ok(guard) = db.lock() {
            let _ =
                guard.provider_model_catalog_query_config_save(&provider.id, Some(&query_config));
        }
    }
    let override_pref = input
        .models_dev_provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(saved_pref.as_deref());
    let preferred = crate::services::models_dev::resolve_provider_id(
        &models_dev_res.index,
        &provider,
        override_pref,
    );
    Ok(ModelCatalogResult::from_snapshot_enriched(
        snapshot,
        &models_dev_res.index,
        preferred.as_deref(),
    )
    .with_models_dev_meta(models_dev_res.source, models_dev_res.error))
}

#[tauri::command]
pub async fn provider_model_catalog_query(
    db: State<'_, Arc<Mutex<Database>>>,
    input: ProviderModelCatalogQueryInput,
) -> Result<ModelCatalogResult, String> {
    provider_model_catalog_query_inner(db.inner(), input).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevQueryInput {
    #[serde(default)]
    pub provider_id: Option<String>,
    #[serde(default)]
    pub models_dev_provider_id: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub supports_image: Option<bool>,
    #[serde(default)]
    pub supports_reasoning: Option<bool>,
    #[serde(default)]
    pub min_context_window: Option<u64>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevQueryResult {
    pub providers: Vec<crate::services::models_dev::ModelsDevProviderSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended_provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_provider_id: Option<String>,
    pub models: Vec<crate::shared_runtime::model_mapping::ClientModel>,
    pub total_models: usize,
    pub fetched_at: String,
    pub from_cache: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn models_dev_query_inner(
    db: &Arc<Mutex<Database>>,
    input: ModelsDevQueryInput,
) -> Result<ModelsDevQueryResult, String> {
    let (provider, saved_provider_id) = {
        let db = db.lock().map_err(|_| "Database lock failed")?;
        if let Some(pid) = input
            .provider_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let provider = db
                .provider_get(pid)
                .map_err(|_| "Cannot read provider")?
                .ok_or("Provider not found")?;
            let saved = crate::services::models_dev::get_provider_preference(&db, &provider.id)
                .ok()
                .flatten();
            (Some(provider), saved)
        } else {
            (None, None)
        }
    };

    let fetch_res = crate::services::models_dev::fetch_index(
        provider.as_ref().and_then(|p| p.http_proxy.as_deref()),
    )
    .await;

    let recommended_provider_id = provider.as_ref().and_then(|p| {
        crate::services::models_dev::auto_recommended_provider_id(&fetch_res.index, p)
    });

    let effective_override = input
        .models_dev_provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(saved_provider_id.as_deref());

    let active_provider_id = match provider.as_ref() {
        Some(p) => crate::services::models_dev::resolve_provider_id(
            &fetch_res.index,
            p,
            effective_override,
        ),
        None => effective_override
            .filter(|id| {
                *id != crate::services::models_dev::MODELS_DEV_PROVIDER_ALL
                    && fetch_res.index.providers.contains_key(*id)
            })
            .map(str::to_string),
    };

    let (models, total_models) = crate::services::models_dev::query_models(
        &fetch_res.index,
        active_provider_id.as_deref(),
        input.search.as_deref(),
        input.supports_image,
        input.supports_reasoning,
        input.min_context_window,
        input.limit,
    );

    Ok(ModelsDevQueryResult {
        providers: crate::services::models_dev::provider_summaries(&fetch_res.index),
        recommended_provider_id,
        saved_provider_id,
        active_provider_id,
        models,
        total_models,
        fetched_at: fetch_res.index.fetched_at.clone(),
        from_cache: fetch_res.from_cache,
        error: fetch_res.error,
    })
}

#[tauri::command]
pub async fn models_dev_query(
    db: State<'_, Arc<Mutex<Database>>>,
    input: ModelsDevQueryInput,
) -> Result<ModelsDevQueryResult, String> {
    models_dev_query_inner(db.inner(), input).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevEnrichInput {
    pub provider_id: String,
    pub models: Vec<crate::shared_runtime::model_mapping::ClientModel>,
    #[serde(default)]
    pub models_dev_provider_id: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevEnrichResult {
    pub models: Vec<crate::shared_runtime::model_mapping::ClientModel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_models_dev_provider: Option<String>,
    pub from_cache: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn models_dev_enrich_inner(
    db: &Arc<Mutex<Database>>,
    input: ModelsDevEnrichInput,
) -> Result<ModelsDevEnrichResult, String> {
    let (provider, saved_pref) = {
        let db = db.lock().map_err(|_| "Database lock failed")?;
        let provider = db
            .provider_get(&input.provider_id)
            .map_err(|_| "Cannot read provider")?
            .ok_or("Provider not found")?;
        let pref = crate::services::models_dev::get_provider_preference(&db, &provider.id)
            .ok()
            .flatten();
        (provider, pref)
    };
    let fetch_res = crate::services::models_dev::fetch_index(provider.http_proxy.as_deref()).await;
    let override_pref = input
        .models_dev_provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(saved_pref.as_deref());
    let preferred = crate::services::models_dev::resolve_provider_id(
        &fetch_res.index,
        &provider,
        override_pref,
    );
    let models = crate::services::models_dev::enrich_client_models(
        input.models,
        &fetch_res.index,
        preferred.as_deref(),
    );
    Ok(ModelsDevEnrichResult {
        models,
        matched_models_dev_provider: preferred,
        from_cache: fetch_res.from_cache,
        error: fetch_res.error,
    })
}

#[tauri::command]
pub async fn models_dev_enrich(
    db: State<'_, Arc<Mutex<Database>>>,
    input: ModelsDevEnrichInput,
) -> Result<ModelsDevEnrichResult, String> {
    models_dev_enrich_inner(db.inner(), input).await
}

pub fn models_dev_provider_preference_save_inner(
    db: &Database,
    provider_id: &str,
    models_dev_provider_id: Option<&str>,
) -> Result<Option<String>, String> {
    if db
        .provider_get(provider_id)
        .map_err(|_| "Cannot read provider")?
        .is_none()
    {
        return Err("Provider not found".into());
    }
    crate::services::models_dev::save_provider_preference(db, provider_id, models_dev_provider_id)
}

#[tauri::command]
pub fn models_dev_provider_preference_save(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
    models_dev_provider_id: Option<String>,
) -> Result<Option<String>, String> {
    let db = db.lock().map_err(|_| "Database lock failed")?;
    models_dev_provider_preference_save_inner(&db, &provider_id, models_dev_provider_id.as_deref())
}
