use crate::db::Database;
use crate::models::{
    CreateApiKeyInput, CreateProviderInput, ExportApiKey, ExportData, ExportOptions,
    ExportProvider, ImportOptions, ImportResult,
};

pub fn export_all(db: &Database) -> Result<ExportData, String> {
    export_selected(db, &ExportOptions::default())
}

pub fn export_selected(db: &Database, options: &ExportOptions) -> Result<ExportData, String> {
    let mut export_providers = Vec::new();

    if options.include_providers {
        let providers = db.provider_list().map_err(|e| e.to_string())?;
        for provider in providers {
            let keys = db.api_key_list(&provider.id).map_err(|e| e.to_string())?;
            let export_keys: Vec<ExportApiKey> = keys
                .into_iter()
                .map(|k| ExportApiKey {
                    id: k.id,
                    alias: k.alias,
                    value: if options.include_api_keys {
                        k.value
                    } else {
                        String::new()
                    },
                    types: Some(k.types),
                    priority: k.priority,
                    config: k.config,
                    client_configs: k.client_configs,
                    model_mapping: k.model_mapping,
                    usage_type: Some(k.usage_type),
                    usage_url: k.usage_url,
                    usage_path: k.usage_path,
                    // Headers can carry a credential, so they follow the key
                    // value's redaction switch.
                    usage_headers: if options.include_api_keys {
                        k.usage_headers
                    } else {
                        None
                    },
                    usage_script: k.usage_script,
                    query_config: k.query_config,
                    access_token: if options.include_api_keys {
                        k.access_token
                    } else {
                        None
                    },
                    account_user_id: k.account_user_id,
                    custom_usage_script: k.custom_usage_script,
                })
                .collect();

            export_providers.push(ExportProvider {
                id: provider.id,
                name: provider.name,
                provider_type: "custom".to_string(),
                base_url: provider.base_url,
                http_proxy: provider.http_proxy,
                website: provider.website,
                remark: provider.remark,
                icon: provider.icon,
                wallet_balance_type: Some(provider.wallet_balance_type),
                wallet_balance_url: provider.wallet_balance_url,
                wallet_balance_path: provider.wallet_balance_path,
                wallet_balance_headers: if options.include_api_keys {
                    provider.wallet_balance_headers
                } else {
                    None
                },
                usage_type: Some(provider.usage_type),
                usage_url: provider.usage_url,
                usage_path: provider.usage_path,
                usage_headers: if options.include_api_keys {
                    provider.usage_headers
                } else {
                    None
                },
                wallet_balance_script: provider.wallet_balance_script,
                request_headers: if options.include_api_keys {
                    provider.request_headers
                } else {
                    // A header can carry a credential, so it follows the same
                    // redaction switch as the key value.
                    None
                },
                preset_id: Some(provider.preset_id),
                query_scope: Some(provider.query_scope),
                default_key_config: provider.default_key_config,
                request_adapter: Some(provider.request_adapter),
                responses_rectifier: provider.responses_rectifier,
                query_config: provider.query_config,
                api_keys: export_keys,
            });
        }
    }

    let usage_logs = if options.include_usage_logs {
        db.usage_log_list_all().map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };
    let request_logs = if options.include_request_logs {
        db.request_log_list_all().map_err(|e| e.to_string())?
    } else {
        Vec::new()
    };

    Ok(ExportData {
        version: "2.0".to_string(),
        exported_at: chrono::Utc::now().to_rfc3339(),
        providers: export_providers,
        usage_logs,
        request_logs,
    })
}

fn best_legacy_target_key_idx(keys: &[ExportApiKey], require_id: bool) -> Option<usize> {
    keys.iter()
        .enumerate()
        .filter(|(_, ek)| !ek.value.is_empty() && (!require_id || !ek.id.is_empty()))
        .filter(|(_, ek)| {
            ek.usage_script
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
                && ek.query_config.is_none()
        })
        .min_by_key(|(idx, ek)| (ek.priority, *idx))
        .map(|(idx, _)| idx)
}

pub fn import_all(
    db: &Database,
    data: &ExportData,
    options: &ImportOptions,
) -> Result<ImportResult, String> {
    let mut imported = 0;
    let mut skipped = 0;
    let mut errors = Vec::new();

    let preserve_ids = data.version.starts_with('2');

    for ep in &data.providers {
        // Check if provider with same name exists
        let existing = db.provider_list().map_err(|e| e.to_string())?;
        let exists = existing.iter().find(|p| p.name == ep.name);

        if exists.is_some() && !options.overwrite {
            skipped += 1;
            continue;
        }

        // Delete existing if overwriting
        if let Some(existing_provider) = exists {
            if options.overwrite {
                if let Err(e) = db.provider_delete(&existing_provider.id) {
                    errors.push(format!(
                        "Failed to delete existing provider {}: {}",
                        ep.name, e
                    ));
                    continue;
                }
            }
        }

        // Create provider
        if preserve_ids && !ep.id.is_empty() {
            // NOTE: we preserve IDs from export so that logs keep relationships.
            // The old `type` column was dropped from the schema, so the export
            // field of the same name is intentionally not written back.
            let preset_id = ep
                .preset_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(crate::shared_runtime::PRESET_CUSTOM);
            let default_key_config = ep
                .default_key_config
                .as_ref()
                .and_then(crate::shared_runtime::serialize_default_key_config);
            if let Err(e) = db.conn.execute(
                "INSERT OR REPLACE INTO providers (id, name, base_url, http_proxy, website, remark, token, icon,
                    wallet_balance_type, wallet_balance_url, wallet_balance_path, wallet_balance_headers,
                    wallet_balance_user_id, usage_type, usage_url, usage_path, usage_headers, is_active,
                    preset_id, default_key_config, request_adapter, wallet_balance_script, request_headers,
                    query_scope, responses_rectifier)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, 'none', NULL, NULL, NULL, NULL, 'none', NULL, NULL, NULL, 1, ?8, ?9, ?10, NULL, ?11, 'key', ?12)",
                rusqlite::params![
                    ep.id,
                    ep.name,
                    ep.base_url,
                    ep.http_proxy,
                    ep.website,
                    ep.remark,
                    ep.icon,
                    preset_id,
                    default_key_config,
                    // An old export can name an adapter this build retired;
                    // normalising here keeps the imported row editable.
                    crate::shared_runtime::normalize_request_adapter(
                        ep.request_adapter.as_deref().unwrap_or("none"),
                    ),
                    ep.request_headers,
                    if ep.responses_rectifier { 1i32 } else { 0i32 },
                ],
            ) {
                errors.push(format!("Failed to import {}: {}", ep.name, e));
                continue;
            }

            // Create API keys (preserve IDs)
            let legacy_provider_query = ep
                .wallet_balance_script
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let target_idx = best_legacy_target_key_idx(&ep.api_keys, true);
            for (idx, ek) in ep.api_keys.iter().enumerate() {
                if ek.id.is_empty() || ek.value.is_empty() {
                    continue;
                }
                let use_legacy = target_idx == Some(idx)
                    && (legacy_provider_query.is_some() || ep.query_config.is_some());
                if let Err(e) = db.api_key_create_with_id(
                    &ek.id,
                    &CreateApiKeyInput {
                        provider_id: ep.id.clone(),
                        alias: ek.alias.clone(),
                        value: ek.value.clone(),
                        types: ek.types.clone(),
                        priority: Some(ek.priority),
                        is_active: Some(true),
                        config: ek.config.clone(),
                        client_configs: ek.client_configs.clone(),
                        usage_type: ek.usage_type.clone(),
                        usage_url: ek.usage_url.clone(),
                        usage_path: ek.usage_path.clone(),
                        usage_headers: ek.usage_headers.clone(),
                        usage_script: if use_legacy {
                            legacy_provider_query.clone()
                        } else {
                            ek.usage_script.clone()
                        },
                        query_config: if use_legacy {
                            ep.query_config.clone()
                        } else {
                            ek.query_config.clone()
                        },
                        access_token: ek.access_token.clone(),
                        account_user_id: ek.account_user_id.clone(),
                        custom_usage_script: ek.custom_usage_script.clone(),
                        model_mapping: ek.model_mapping.clone(),
                    },
                ) {
                    errors.push(format!("Failed to import key for {}: {}", ep.name, e));
                }
            }

            imported += 1;
        } else {
            // Backward-compatible import for old exports that don't carry stable IDs.
            match db.provider_create(&CreateProviderInput {
                name: ep.name.clone(),
                base_url: ep.base_url.clone(),
                http_proxy: ep.http_proxy.clone(),
                website: ep.website.clone(),
                remark: ep.remark.clone(),
                token: None,
                icon: ep.icon.clone(),
                wallet_balance_type: None,
                wallet_balance_url: None,
                wallet_balance_path: None,
                wallet_balance_headers: None,
                wallet_balance_user_id: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                preset_id: ep.preset_id.clone(),
                default_key_config: ep.default_key_config.clone(),
                request_adapter: ep.request_adapter.clone(),
                responses_rectifier: Some(ep.responses_rectifier),
                wallet_balance_script: None,
                request_headers: ep.request_headers.clone(),
                query_config: None,
            }) {
                Ok(provider) => {
                    let legacy_provider_query = ep
                        .wallet_balance_script
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let target_idx = best_legacy_target_key_idx(&ep.api_keys, false);
                    for (idx, ek) in ep.api_keys.iter().enumerate() {
                        if ek.value.is_empty() {
                            continue;
                        }
                        let use_legacy = target_idx == Some(idx)
                            && (legacy_provider_query.is_some() || ep.query_config.is_some());
                        if let Err(e) = db.api_key_create(&CreateApiKeyInput {
                            provider_id: provider.id.clone(),
                            alias: ek.alias.clone(),
                            value: ek.value.clone(),
                            types: ek.types.clone(),
                            priority: Some(ek.priority),
                            is_active: Some(true),
                            config: ek.config.clone(),
                            client_configs: ek.client_configs.clone(),
                            usage_type: ek.usage_type.clone(),
                            usage_url: ek.usage_url.clone(),
                            usage_path: ek.usage_path.clone(),
                            usage_headers: ek.usage_headers.clone(),
                            usage_script: if use_legacy {
                                legacy_provider_query.clone()
                            } else {
                                ek.usage_script.clone()
                            },
                            query_config: if use_legacy {
                                ep.query_config.clone()
                            } else {
                                ek.query_config.clone()
                            },
                            access_token: ek.access_token.clone(),
                            account_user_id: ek.account_user_id.clone(),
                            custom_usage_script: ek.custom_usage_script.clone(),
                            model_mapping: ek.model_mapping.clone(),
                        }) {
                            errors.push(format!("Failed to import key for {}: {}", ep.name, e));
                        }
                    }
                    imported += 1;
                }
                Err(e) => errors.push(format!("Failed to import {}: {}", ep.name, e)),
            }
        }
    }

    // Import logs (usage + request). Projects are intentionally NOT imported, so we temporarily
    // disable foreign key checks while inserting logs that reference project_id.
    // Only import logs if present (old exports default to empty lists).
    if data.usage_logs.is_empty() && data.request_logs.is_empty() {
        return Ok(ImportResult {
            imported,
            skipped,
            errors,
        });
    }

    let disable_fk_and_begin = db
        .conn
        .execute_batch("PRAGMA foreign_keys = OFF; BEGIN IMMEDIATE;")
        .map_err(|e| e.to_string());

    if disable_fk_and_begin.is_ok() {
        let import_logs_result: Result<(), String> = (|| {
            for log in &data.usage_logs {
                db.usage_log_upsert(log).map_err(|e| e.to_string())?;
            }
            for log in &data.request_logs {
                db.request_log_upsert(log).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();

        match import_logs_result {
            Ok(()) => {
                let _ = db.conn.execute_batch("COMMIT; PRAGMA foreign_keys = ON;");
            }
            Err(e) => {
                let _ = db.conn.execute_batch("ROLLBACK; PRAGMA foreign_keys = ON;");
                errors.push(format!("Failed to import logs: {}", e));
            }
        }
    } else {
        errors.push("Failed to start log import transaction".to_string());
    }

    Ok(ImportResult {
        imported,
        skipped,
        errors,
    })
}

pub fn validate(data: &serde_json::Value) -> bool {
    data.get("version").is_some() && data.get("providers").and_then(|p| p.as_array()).is_some()
}
