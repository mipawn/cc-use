//! Explicit provider model inventories; independent of per-client runtime catalogs.
use crate::db::Database;
use crate::models::{GatewayConnectionConfig, ProviderModelCatalog, ProviderModelQueryConfig};
use crate::shared_runtime::{
    gateway_connection, gateway_model_policy::valid_model_id, model_mapping,
    model_mapping::ClientModel,
};
use rusqlite::OptionalExtension;
use std::collections::HashSet;

fn trim_non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_query_config_json(raw: Option<String>) -> Option<ProviderModelQueryConfig> {
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<ProviderModelQueryConfig>(trimmed).ok()
}

fn normalize_query_config(
    config: Option<&ProviderModelQueryConfig>,
) -> Result<Option<ProviderModelQueryConfig>, String> {
    let Some(config) = config else {
        return Ok(None);
    };
    let api_key_id = trim_non_empty(config.api_key_id.as_deref());
    let base_url_input = trim_non_empty(config.base_url.as_deref());
    let auth_scheme_input = trim_non_empty(Some(config.auth_scheme.as_str()));
    let user_agent_input = trim_non_empty(config.user_agent.as_deref());

    if api_key_id.is_none()
        && base_url_input.is_none()
        && auth_scheme_input.is_none()
        && user_agent_input.is_none()
    {
        return Ok(None);
    }

    let validated = gateway_connection::normalize_config(Some(&GatewayConnectionConfig {
        base_url: base_url_input,
        auth_scheme: auth_scheme_input.unwrap_or_else(|| "bearer".to_string()),
        user_agent: user_agent_input,
        strict_model_catalog: false,
    }))?;

    Ok(Some(ProviderModelQueryConfig {
        api_key_id,
        base_url: validated.base_url,
        auth_scheme: validated.auth_scheme,
        user_agent: validated.user_agent,
    }))
}

impl Database {
    pub fn provider_model_catalog_get(
        &self,
        provider_id: &str,
    ) -> Result<ProviderModelCatalog, String> {
        if self
            .provider_get(provider_id)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Err("Provider not found".into());
        }
        self.conn
            .query_row(
                "SELECT models_json, revision, updated_at, query_config_json FROM provider_model_catalogs WHERE provider_id=?1",
                [provider_id],
                |row| {
                    let raw: String = row.get(0)?;
                    let models =
                        serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
                    let query_config_raw: Option<String> = row.get(3)?;
                    Ok(ProviderModelCatalog {
                        models,
                        revision: row.get(1)?,
                        updated_at: Some(row.get(2)?),
                        query_config: parse_query_config_json(query_config_raw),
                    })
                },
            )
            .optional()
            .map_err(|_| "Cannot read provider model catalog".to_string())
            .map(|v| {
                v.unwrap_or(ProviderModelCatalog {
                    models: vec![],
                    revision: 0,
                    updated_at: None,
                    query_config: None,
                })
            })
    }

    pub fn provider_model_catalog_save(
        &self,
        provider_id: &str,
        models: &[ClientModel],
        revision: i64,
    ) -> Result<ProviderModelCatalog, String> {
        if models.len() > 10_000 {
            return Err("Provider model catalog is too large".into());
        }
        let mut seen = HashSet::new();
        let mut normalized = Vec::new();
        for model in models {
            if !valid_model_id(&model.id)
                || model.display_name.len() > 1024
                || model.display_name.chars().any(char::is_control)
            {
                return Err("Provider model ID or display name is invalid".into());
            }
            if seen.insert(model.id.clone()) {
                let mut model = model.clone();
                model.display_name = model.display_name.trim().to_string();
                if model.display_name.is_empty() {
                    model.display_name = model.id.clone();
                }
                model.context_window = model.context_window.filter(|v| *v > 0);
                model.max_output_tokens = model.max_output_tokens.filter(|v| *v > 0);
                model.reasoning_efforts = if model.supports_reasoning == Some(false) {
                    None
                } else {
                    model_mapping::normalize_reasoning_efforts(model.reasoning_efforts)
                };
                model.supports_reasoning = model
                    .supports_reasoning
                    .or_else(|| model.reasoning_efforts.as_ref().map(|_| true));
                model.api = model_mapping::normalize_model_protocol(model.api);
                normalized.push(model);
            }
        }
        let raw = serde_json::to_string(&normalized)
            .map_err(|_| "Cannot encode provider model catalog")?;
        if raw.len() > 8 * 1024 * 1024 {
            return Err("Provider model catalog is too large".into());
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|_| "Cannot save provider model catalog")?;
        let now = chrono::Utc::now().to_rfc3339();
        // Conditional UPSERT makes optimistic concurrency atomic, including first save.
        let current: Option<i64> = tx
            .query_row(
                "SELECT revision FROM provider_model_catalogs WHERE provider_id=?1",
                [provider_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| "Cannot read provider model catalog")?;
        if current.unwrap_or(0) != revision {
            return Err("Provider model catalog changed; reload before saving".into());
        }
        let next = revision
            .checked_add(1)
            .filter(|v| *v > 0)
            .ok_or("Invalid provider model catalog revision")?;
        tx.execute("INSERT INTO provider_model_catalogs(provider_id,models_json,revision,updated_at) VALUES (?1,?2,?3,?4) ON CONFLICT(provider_id) DO UPDATE SET models_json=excluded.models_json,revision=excluded.revision,updated_at=excluded.updated_at", rusqlite::params![provider_id, raw, next, now]).map_err(|_| "Cannot save provider model catalog")?;
        let query_config_raw: Option<String> = tx
            .query_row(
                "SELECT query_config_json FROM provider_model_catalogs WHERE provider_id=?1",
                [provider_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| "Cannot read provider model catalog")?
            .flatten();
        tx.commit()
            .map_err(|_| "Cannot save provider model catalog")?;
        Ok(ProviderModelCatalog {
            models: normalized,
            revision: next,
            updated_at: Some(now),
            query_config: parse_query_config_json(query_config_raw),
        })
    }

    pub fn provider_model_catalog_query_config_save(
        &self,
        provider_id: &str,
        query_config: Option<&ProviderModelQueryConfig>,
    ) -> Result<Option<ProviderModelQueryConfig>, String> {
        if self
            .provider_get(provider_id)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Err("Provider not found".into());
        }
        let normalized = normalize_query_config(query_config)?;
        let raw_json = normalized
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| "Cannot encode provider model query configuration")?;
        let now = chrono::Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO provider_model_catalogs(provider_id,models_json,revision,updated_at,query_config_json) VALUES (?1,'[]',0,?2,?3) ON CONFLICT(provider_id) DO UPDATE SET query_config_json=excluded.query_config_json",
                rusqlite::params![provider_id, now, raw_json],
            )
            .map_err(|_| "Cannot save provider model query configuration".to_string())?;
        Ok(normalized)
    }
}
