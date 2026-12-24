//! Codex Desktop 配置级接管
//!
//! 基于 cc-switch preserve 模式(线上验证):key 写进 config.toml 的
//! `experimental_bearer_token`(per-provider 或顶层),**不碰 `auth.json`**
//! 以保留官方 ChatGPT OAuth 登录(及依赖它的插件能力)。
//!
//! ## 接管策略
//!
//! - **不写 `auth.json`**(保住用户的官方登录/OAuth tokens)
//! - 写 `~/.codex/config.toml`:
//!   - `model_provider = "cc-use"`
//!   - `[model_providers.cc-use]`:base_url 指向 daemon、wire_api="responses"
//!   - `experimental_bearer_token = "<session-token>"`(写进 cc-use 表或顶层)
//! - 保留用户其他配置(mcp_servers / projects / marketplaces 等)
//! - 接管前备份 config.toml/auth.json 到带时间戳子目录,恢复时还原
//!
//! ## 写入内容(参考 cc-switch)
//!
//! `config.toml`:
//! ```toml
//! model_provider = "cc-use"
//! model = "gpt-5.5"
//! model_reasoning_effort = "high"
//!
//! [model_providers.cc-use]
//! name = "CC Use"
//! base_url = "http://127.0.0.1:<proxy_port>/v1"
//! wire_api = "responses"
//! experimental_bearer_token = "session-xxxx"
//! ```
//!
//! `requires_openai_auth = true` 用于通过 Codex Desktop 的模型/思考强度
//! 控件门槛；请求地址仍由 `base_url` 决定，代理鉴权继续使用 provider 的
//! `experimental_bearer_token`。daemon 识别 `session-` 前缀路由到对应 provider。
//!
//! 适配点:`cli_type = "codex-app"` session 用于标记 Codex Desktop
//! 接管请求；请求会按原始路径转发到当前 provider。

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use toml_edit::DocumentMut;

/// 接管会覆写的顶层键。恢复时逐个回填,而不是整份文件替换。
const OVERWRITTEN_TOP_LEVEL_KEYS: &[&str] = &[
    "openai_base_url",
    "model_provider",
    "model",
    "model_reasoning_effort",
];

const DEPRECATED_TOP_LEVEL_KEY: &str = "disable_response_storage";
pub const CODEX_COEXIST_BACKEND_PATH: &str = "/backend-api/codex";
const CODEX_COEXIST_COLLISION_PREFIX: &str = "cc-use/";

const CC_USE_PROVIDER_KEY: &str = "cc-use";
/// 默认钉死的 Codex 模型(Codex Desktop 当前主力模型)。
const DEFAULT_CODEX_MODEL: &str = "gpt-5.5";
#[cfg(test)]
const DEEPSEEK_CODEX_MODEL: &str = "deepseek-v4-flash";
const DEEPSEEK_CODEX_CATALOG: &str = include_str!("../../resources/deepseek-codex-models.json");
#[cfg(test)]
const DEEPSEEK_FALLBACK_MODEL_IDS: [&str; 2] = ["deepseek-v4-flash", "deepseek-v4-pro"];

fn find_deepseek_catalog_template(model_id: &str) -> Option<serde_json::Value> {
    let model_name = model_id.rsplit('/').next().unwrap_or(model_id);
    if !matches!(
        model_name.to_ascii_lowercase().as_str(),
        "deepseek-v4-flash" | "deepseek-v4-pro"
    ) {
        return None;
    }
    let catalog: serde_json::Value = serde_json::from_str(DEEPSEEK_CODEX_CATALOG).ok()?;
    catalog["models"]
        .as_array()?
        .iter()
        .find(|entry| {
            entry["slug"]
                .as_str()
                .is_some_and(|slug| slug.eq_ignore_ascii_case(model_name))
        })
        .cloned()
}

/// Read official built-in Codex models from local cache files (best-effort, never errors).
pub(crate) fn read_official_codex_models(codex_dir: &Path) -> Vec<serde_json::Value> {
    for filename in ["models_cache.json", "models_cache.codex_work_desktop.json"] {
        let path = codex_dir.join(filename);
        let Ok(raw) = fs::read_to_string(path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(models) = parsed["models"].as_array() {
            if !models.is_empty() {
                return models.clone();
            }
        }
    }
    Vec::new()
}

pub(crate) struct CoexistCatalogBuild {
    pub merged_catalog_json: String,
    /// Maps exposed Codex coexist slug -> original client model ID.
    pub model_slug_map: std::collections::BTreeMap<String, String>,
}

fn disambiguate_coexist_slug(original_slug: &str, used_slugs: &HashSet<String>) -> String {
    let base = format!("{CODEX_COEXIST_COLLISION_PREFIX}{original_slug}");
    if !used_slugs.contains(&base.to_ascii_lowercase()) {
        return base;
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !used_slugs.contains(&candidate.to_ascii_lowercase()) {
            return candidate;
        }
        suffix += 1;
    }
}

fn disambiguate_coexist_display_name(
    original_display: &str,
    original_slug: &str,
    provider_name: &str,
) -> String {
    let base = if original_display.trim().is_empty() {
        original_slug
    } else {
        original_display.trim()
    };
    let tag = provider_name.trim();
    if !tag.is_empty() && !base.to_ascii_lowercase().contains(&tag.to_ascii_lowercase()) {
        format!("{base} ({tag})")
    } else {
        format!("{base} (cc-use)")
    }
}

/// Merge official Codex models with custom provider models so both appear in the
/// Codex Desktop picker simultaneously. Official models are never dropped;
/// colliding custom models are disambiguated with a `cc-use/` slug prefix.
pub(crate) fn build_coexist_codex_catalog_with_provider(
    official_models: Vec<serde_json::Value>,
    custom_catalog_json: &str,
    provider_name: &str,
) -> Result<CoexistCatalogBuild, String> {
    let custom_catalog: serde_json::Value =
        serde_json::from_str(custom_catalog_json).map_err(|error| error.to_string())?;
    let custom_models = custom_catalog["models"]
        .as_array()
        .cloned()
        .unwrap_or_default();

    let mut merged: Vec<serde_json::Value> = official_models;
    let mut used_slugs: HashSet<String> = merged
        .iter()
        .filter_map(|entry| entry["slug"].as_str().map(|s| s.to_ascii_lowercase()))
        .collect();

    let max_official_priority = merged
        .iter()
        .filter(|entry| entry["visibility"].as_str() == Some("list"))
        .filter_map(|entry| entry["priority"].as_i64())
        .max()
        .unwrap_or(10);

    let mut model_slug_map = std::collections::BTreeMap::new();
    for (idx, mut model) in custom_models.into_iter().enumerate() {
        let original_slug = model["slug"]
            .as_str()
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if original_slug.is_empty() {
            continue;
        }
        let exposed_slug = if used_slugs.contains(&original_slug.to_ascii_lowercase()) {
            let slug = disambiguate_coexist_slug(&original_slug, &used_slugs);
            let orig_display = model["display_name"].as_str().unwrap_or(&original_slug);
            let next_display =
                disambiguate_coexist_display_name(orig_display, &original_slug, provider_name);
            model["slug"] = serde_json::json!(slug);
            model["display_name"] = serde_json::json!(next_display);
            slug
        } else {
            original_slug.clone()
        };
        used_slugs.insert(exposed_slug.to_ascii_lowercase());
        model_slug_map.insert(exposed_slug, original_slug);
        model["visibility"] = serde_json::json!("list");
        model["priority"] = serde_json::json!(max_official_priority + 1 + idx as i64);
        merged.push(model);
    }

    let merged_catalog_json =
        serde_json::to_string_pretty(&serde_json::json!({ "models": merged }))
            .map_err(|error| format!("生成 Codex 合并模型目录失败: {}", error))?;
    Ok(CoexistCatalogBuild {
        merged_catalog_json,
        model_slug_map,
    })
}

#[cfg(test)]
pub(crate) fn build_coexist_codex_catalog(
    official_models: Vec<serde_json::Value>,
    custom_catalog_json: &str,
) -> Result<String, String> {
    build_coexist_codex_catalog_with_provider(official_models, custom_catalog_json, "")
        .map(|built| built.merged_catalog_json)
}

fn catalog_contains_model(catalog_json: &str, model: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(catalog_json)
        .ok()
        .and_then(|value| value["models"].as_array().cloned())
        .is_some_and(|models| {
            models.iter().any(|entry| {
                entry["slug"]
                    .as_str()
                    .is_some_and(|slug| slug.eq_ignore_ascii_case(model))
            })
        })
}

pub(crate) fn is_cc_use_coexist_base_url(raw: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches('/');
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return false;
    };
    if parsed.scheme() != "http"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return false;
    }
    let is_loopback_host = matches!(
        parsed.host_str(),
        Some("127.0.0.1") | Some("localhost") | Some("[::1]")
    );
    is_loopback_host && parsed.path() == CODEX_COEXIST_BACKEND_PATH && parsed.port().is_some()
}

/// Read-only check across `~/.codex/state_*.sqlite` for historical threads created
/// under the `cc-use` provider. Never creates or mutates any Codex database.
/// On lock/IO errors, conservatively returns `true` so `[model_providers.cc-use]`
/// is not dropped while history might still depend on it.
pub(crate) fn has_legacy_cc_use_threads(codex_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(codex_dir) else {
        return false;
    };
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("state_") || !name.ends_with(".sqlite") {
            continue;
        }
        let conn = match rusqlite::Connection::open_with_flags(&path, flags) {
            Ok(conn) => conn,
            Err(err) => {
                log::warn!(
                    "codex history check could not open {} read-only (keeping cc-use table): {err}",
                    path.display()
                );
                return true;
            }
        };
        let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
        match conn.query_row(
            "SELECT 1 FROM threads WHERE model_provider = ?1 LIMIT 1",
            [CC_USE_PROVIDER_KEY],
            |_| Ok(true),
        ) {
            Ok(true) => return true,
            Ok(false) | Err(rusqlite::Error::QueryReturnedNoRows) => continue,
            Err(rusqlite::Error::SqliteFailure(_, Some(ref msg)))
                if msg.contains("no such table") =>
            {
                continue;
            }
            Err(err) => {
                log::warn!(
                    "codex history check failed on {} (keeping cc-use table): {err}",
                    path.display()
                );
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
fn is_official_deepseek_base_url(base_url: &str) -> bool {
    url::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(ToOwned::to_owned))
        .is_some_and(|host| host.eq_ignore_ascii_case("api.deepseek.com"))
}

#[cfg(test)]
fn deepseek_fallback_model_ids() -> Vec<String> {
    DEEPSEEK_FALLBACK_MODEL_IDS
        .iter()
        .map(|model| (*model).to_string())
        .collect()
}

fn is_deepseek_reasoning_model(model_id: &str) -> bool {
    let model_id = model_id.to_ascii_lowercase();
    let model_name = model_id.rsplit('/').next().unwrap_or(&model_id);
    matches!(
        model_name,
        "deepseek-v4-flash" | "deepseek-v4-pro" | "deepseek-reasoner"
    )
}

fn is_deepseek_flash_model(model_id: &str) -> bool {
    model_id
        .rsplit('/')
        .next()
        .is_some_and(|model_name| model_name.eq_ignore_ascii_case("deepseek-v4-flash"))
}

fn model_display_name(model_id: &str) -> String {
    match model_id.to_ascii_lowercase().as_str() {
        "deepseek-v4-flash" => "DeepSeek V4 Flash".to_string(),
        "deepseek-v4-pro" => "DeepSeek V4 Pro".to_string(),
        _ => model_id.to_string(),
    }
}

fn select_default_codex_model(model_ids: &[String]) -> Option<String> {
    [
        "deepseek-v4-flash",
        "deepseek-v4-pro",
        "gpt-5.6-sol",
        "gpt-5.5",
    ]
    .iter()
    .find_map(|preferred| {
        model_ids
            .iter()
            .find(|model| {
                model.eq_ignore_ascii_case(preferred)
                    || model
                        .rsplit('/')
                        .next()
                        .is_some_and(|name| name.eq_ignore_ascii_case(preferred))
            })
            .cloned()
    })
    .or_else(|| model_ids.first().cloned())
}

/// Build the catalog Codex Desktop reads at startup. Slugs are the provider's
/// client-visible model ids. The proxy resolves upstream aliases separately.
fn build_codex_model_catalog(provider_name: &str, model_ids: &[String]) -> Result<String, String> {
    if model_ids.is_empty() {
        return Err("供应商未返回可用模型".to_string());
    }

    let models = model_ids
        .iter()
        .enumerate()
        .map(|(priority, model_id)| {
            if let Some(mut template) = find_deepseek_catalog_template(model_id) {
                template["slug"] = serde_json::json!(model_id);
                template["display_name"] = serde_json::json!(model_display_name(model_id));
                template["description"] =
                    serde_json::json!(format!("{} via {}", model_id, provider_name));
                template["priority"] = serde_json::json!(priority);
                return template;
            }
            let is_deepseek = is_deepseek_reasoning_model(model_id);
            let context_window = if is_deepseek { 1_000_000 } else { 128_000 };
            let reasoning_levels = if is_deepseek_flash_model(model_id) {
                serde_json::json!([
                    {
                        "effort": "low",
                        "description": "Low DeepSeek reasoning effort"
                    },
                    {
                        "effort": "high",
                        "description": "High DeepSeek reasoning effort"
                    },
                    {
                        "effort": "xhigh",
                        "description": "Maximum DeepSeek reasoning effort"
                    }
                ])
            } else if is_deepseek {
                serde_json::json!([
                    {
                        "effort": "high",
                        "description": "High reasoning effort"
                    },
                    {
                        "effort": "xhigh",
                        "description": "Maximum DeepSeek reasoning effort"
                    }
                ])
            } else {
                serde_json::json!([])
            };

            let mut entry = serde_json::json!({
                "slug": model_id,
                "display_name": model_display_name(model_id),
                "description": format!("{} via {}", model_id, provider_name),
                "shell_type": "shell_command",
                "visibility": "list",
                "supported_in_api": true,
                "priority": priority,
                "base_instructions": "You are Codex, a coding agent. Follow the user's instructions and work carefully in the current repository.",
                "supported_reasoning_levels": reasoning_levels,
                "supports_reasoning_summaries": is_deepseek,
                "default_reasoning_summary": if is_deepseek { "auto" } else { "none" },
                "support_verbosity": false,
                "default_verbosity": "low",
                "apply_patch_tool_type": "freeform",
                "truncation_policy": { "mode": "tokens", "limit": 10000 },
                "supports_parallel_tool_calls": true,
                "supports_image_detail_original": false,
                "experimental_supported_tools": [],
                "input_modalities": ["text"],
                "context_window": context_window,
                "max_context_window": context_window,
                "effective_context_window_percent": 95,
                "auto_compact_token_limit": context_window * 9 / 10,
                "comp_hash": "cc-use-v1"
            });
            if is_deepseek {
                entry["default_reasoning_level"] = serde_json::json!("high");
            }
            entry
        })
        .collect::<Vec<_>>();

    serde_json::to_string_pretty(&serde_json::json!({ "models": models }))
        .map_err(|error| format!("生成 Codex 模型目录失败: {}", error))
}

fn build_configured_codex_catalog(
    provider_name: &str,
    models: &[crate::shared_runtime::model_mapping::ClientModel],
) -> Result<String, String> {
    let ids = models
        .iter()
        .map(|model| model.id.clone())
        .collect::<Vec<_>>();
    let catalog = build_codex_model_catalog(provider_name, &ids)?;
    let mut value: serde_json::Value =
        serde_json::from_str(&catalog).map_err(|error| error.to_string())?;
    if let Some(entries) = value["models"].as_array_mut() {
        for (entry, model) in entries.iter_mut().zip(models) {
            entry["display_name"] = serde_json::Value::String(model.display_name.clone());
            if let Some(ctx) = model.context_window.filter(|v| *v > 0) {
                entry["context_window"] = serde_json::json!(ctx);
                entry["max_context_window"] = serde_json::json!(ctx);
                entry["auto_compact_token_limit"] = serde_json::json!(ctx * 9 / 10);
            }
            if let Some(supports_image) = model.supports_image {
                entry["input_modalities"] = if supports_image {
                    serde_json::json!(["text", "image"])
                } else {
                    serde_json::json!(["text"])
                };
            }
            if let Some(efforts) = model.reasoning_efforts.as_ref().filter(|e| !e.is_empty()) {
                let levels: Vec<serde_json::Value> = efforts
                    .iter()
                    .map(|effort| {
                        serde_json::json!({
                            "effort": effort,
                            "description": format!("{effort} reasoning effort")
                        })
                    })
                    .collect();
                entry["supported_reasoning_levels"] = serde_json::Value::Array(levels);
                entry["supports_reasoning_summaries"] = serde_json::json!(true);
                entry["default_reasoning_summary"] = serde_json::json!("auto");
                let default_effort = efforts
                    .iter()
                    .find(|e| e.as_str() == "high")
                    .or_else(|| efforts.iter().find(|e| e.as_str() == "medium"))
                    .or_else(|| efforts.last())
                    .cloned()
                    .unwrap_or_else(|| "high".to_string());
                entry["default_reasoning_level"] = serde_json::Value::String(default_effort);
            } else if model.supports_reasoning == Some(false) {
                entry["supported_reasoning_levels"] = serde_json::json!([]);
                entry["supports_reasoning_summaries"] = serde_json::json!(false);
                entry["default_reasoning_summary"] = serde_json::json!("none");
                if let Some(obj) = entry.as_object_mut() {
                    obj.remove("default_reasoning_level");
                }
            }
        }
    }
    serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
}

/// Preserve published native catalog capabilities when provider discovery
/// supplies them. Friendly labels never determine model capabilities.
fn preserve_provider_catalog_capabilities(
    catalog: &str,
    provider_catalog: &serde_json::Value,
) -> Result<String, String> {
    let mut catalog: serde_json::Value =
        serde_json::from_str(catalog).map_err(|error| error.to_string())?;
    if let Some(models) = catalog["models"].as_array_mut() {
        for model in models {
            let Some(source) = provider_catalog["data"]
                .as_array()
                .and_then(|items| items.iter().find(|entry| entry["id"] == model["slug"]))
            else {
                continue;
            };
            for key in ["context_window", "max_context_window"] {
                if source[key].as_u64().is_some_and(|value| value > 0) {
                    model[key] = source[key].clone();
                }
            }
            for key in [
                "supports_reasoning_summaries",
                "support_verbosity",
                "supports_parallel_tool_calls",
                "supports_image_detail_original",
            ] {
                if source[key].is_boolean() {
                    model[key] = source[key].clone();
                }
            }
            if let Some(levels) = source["supported_reasoning_levels"].as_array() {
                if levels.iter().all(|level| {
                    level["effort"].as_str().is_some_and(|effort| {
                        matches!(
                            effort,
                            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
                        )
                    }) && level["description"].is_string()
                }) {
                    model["supported_reasoning_levels"] =
                        source["supported_reasoning_levels"].clone();
                    if source["default_reasoning_level"]
                        .as_str()
                        .is_some_and(|effort| {
                            levels
                                .iter()
                                .any(|level| level["effort"].as_str() == Some(effort))
                        })
                    {
                        model["default_reasoning_level"] =
                            source["default_reasoning_level"].clone();
                    } else if let Some(object) = model.as_object_mut() {
                        object.remove("default_reasoning_level");
                    }
                }
            }
            if source["input_modalities"].as_array().is_some_and(|values| {
                !values.is_empty()
                    && values.iter().all(|value| {
                        value
                            .as_str()
                            .is_some_and(|kind| matches!(kind, "text" | "image"))
                    })
            }) {
                model["input_modalities"] = source["input_modalities"].clone();
            }
        }
    }
    serde_json::to_string_pretty(&catalog).map_err(|error| error.to_string())
}

fn catalog_default_reasoning_effort(catalog: &str, model: &str) -> Option<String> {
    let catalog: serde_json::Value = serde_json::from_str(catalog).ok()?;
    catalog["models"].as_array()?.iter().find_map(|entry| {
        let slug = entry["slug"].as_str()?;
        if slug != model {
            return None;
        }
        entry["default_reasoning_level"]
            .as_str()
            .map(ToOwned::to_owned)
    })
}

#[derive(Error, Debug)]
pub enum CodexConfigError {
    #[error("Config file not found: {0}")]
    NotFound(String),
    #[error("Failed to read config: {0}")]
    ReadError(String),
    #[error("Failed to parse TOML: {0}")]
    ParseError(String),
    #[error("Failed to write config: {0}")]
    WriteError(String),
    #[error("Failed to create backup: {0}")]
    BackupError(String),
    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodexConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_providers: Option<HashMap<String, ProviderConfig>>,
    #[serde(flatten)]
    pub other: HashMap<String, toml::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub name: String,
    pub base_url: String,
    pub wire_api: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<ProviderAuth>,
    #[serde(flatten)]
    pub other: HashMap<String, toml::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderAuth {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_interval_ms: Option<u64>,
    #[serde(flatten)]
    pub other: HashMap<String, toml::Value>,
}

/// Codex 配置管理器
pub struct CodexConfigManager {
    config_path: PathBuf,
    auth_path: PathBuf,
    backup_dir: PathBuf,
    model_catalog_path: PathBuf,
    model_catalog_state_path: PathBuf,
}

impl CodexConfigManager {
    #[cfg(test)]
    pub(crate) fn for_test(root: &Path) -> Self {
        Self {
            config_path: root.join("codex/config.toml"),
            auth_path: root.join("codex/auth.json"),
            backup_dir: root.join("backups"),
            model_catalog_path: root.join("runtime/catalog.json"),
            model_catalog_state_path: root.join("runtime/catalog-state.json"),
        }
    }

    /// 创建新的配置管理器
    pub fn new() -> Result<Self, CodexConfigError> {
        let home = dirs::home_dir().ok_or_else(|| {
            CodexConfigError::NotFound("Could not find home directory".to_string())
        })?;

        let codex_dir = home.join(".codex");
        let config_path = codex_dir.join("config.toml");
        let auth_path = codex_dir.join("auth.json");
        let backup_dir = home.join(".cc-use").join("backups").join("codex");
        let runtime_dir = home.join(".cc-use").join("runtime");

        Ok(Self {
            config_path,
            auth_path,
            backup_dir,
            model_catalog_path: runtime_dir.join("codex-deepseek-models.json"),
            model_catalog_state_path: runtime_dir.join("codex-model-catalog-state.json"),
        })
    }

    /// 读取当前配置文本
    fn read_text(&self) -> Result<String, CodexConfigError> {
        if !self.config_path.exists() {
            return Ok(String::new());
        }

        fs::read_to_string(&self.config_path).map_err(|e| {
            CodexConfigError::ReadError(format!("{}: {}", self.config_path.display(), e))
        })
    }

    /// 读取当前配置
    pub fn read(&self) -> Result<CodexConfig, CodexConfigError> {
        let text = self.read_text()?;
        if text.trim().is_empty() {
            return Ok(CodexConfig {
                model_provider: None,
                model_providers: None,
                other: HashMap::new(),
            });
        }

        toml::from_str(&text).map_err(|e| {
            CodexConfigError::ParseError(format!("{}: {}", self.config_path.display(), e))
        })
    }

    /// 备份当前 config.toml/auth.json 到带时间戳的子目录,返回该目录路径。
    /// 任一文件不存在则跳过该文件。
    pub fn backup(&self) -> Result<PathBuf, CodexConfigError> {
        let timestamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let dir = self.backup_dir.join(&timestamp);
        fs::create_dir_all(&dir)?;

        if self.config_path.exists() {
            fs::copy(&self.config_path, dir.join("config.toml")).map_err(|e| {
                CodexConfigError::BackupError(format!("Failed to backup config.toml: {}", e))
            })?;
        }
        if self.auth_path.exists() {
            fs::copy(&self.auth_path, dir.join("auth.json")).map_err(|e| {
                CodexConfigError::BackupError(format!("Failed to backup auth.json: {}", e))
            })?;
        }
        Ok(dir)
    }

    /// 最新的备份目录(用于恢复)
    fn latest_backup_dir(&self) -> Option<PathBuf> {
        let mut dirs: Vec<PathBuf> = fs::read_dir(&self.backup_dir)
            .ok()?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs.pop()
    }

    /// 接管配置:写入 cc-use provider + experimental_bearer_token
    pub fn takeover(
        &self,
        session_token: &str,
        proxy_port: u16,
    ) -> Result<PathBuf, CodexConfigError> {
        self.takeover_with_profile(session_token, proxy_port, DEFAULT_CODEX_MODEL, false)
    }

    /// 接管配置,可指定钉死的 model
    pub fn takeover_with_model(
        &self,
        session_token: &str,
        proxy_port: u16,
        model: &str,
    ) -> Result<PathBuf, CodexConfigError> {
        self.takeover_with_profile(session_token, proxy_port, model, false)
    }

    /// 接管配置并选择是否启用 cc-use 托管的 DeepSeek Codex 模型目录。
    pub fn takeover_with_profile(
        &self,
        session_token: &str,
        proxy_port: u16,
        model: &str,
        use_deepseek_catalog: bool,
    ) -> Result<PathBuf, CodexConfigError> {
        self.takeover_with_optional_catalog(
            session_token,
            proxy_port,
            model,
            use_deepseek_catalog.then_some(DEEPSEEK_CODEX_CATALOG),
        )
    }

    pub fn takeover_with_catalog(
        &self,
        session_token: &str,
        proxy_port: u16,
        model: &str,
        catalog: &str,
    ) -> Result<PathBuf, CodexConfigError> {
        self.takeover_with_optional_catalog(session_token, proxy_port, model, Some(catalog))
    }

    fn codex_dir(&self) -> Option<&Path> {
        self.config_path.parent()
    }

    /// Apply coexist mode: keep Codex's built-in `openai` provider and ChatGPT
    /// sign-in, route `openai_base_url` to cc-use's `/backend-api/codex` splitter,
    /// and point `model_catalog_json` at the merged official + custom catalog.
    pub fn apply_coexist(
        &self,
        proxy_port: u16,
        default_model: Option<&str>,
        merged_catalog: &str,
    ) -> Result<PathBuf, CodexConfigError> {
        let original_text = self.read_text()?;
        let backup_path = {
            let is_taken = self.is_taken_over_inner(&original_text)?;
            if !is_taken && (self.config_path.exists() || self.auth_path.exists()) {
                Some(self.backup()?)
            } else {
                None
            }
        };

        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut doc = if original_text.trim().is_empty() {
            DocumentMut::new()
        } else {
            original_text
                .parse::<DocumentMut>()
                .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?
        };

        let configured_provider = doc.get("model_provider").and_then(|item| item.as_str());
        if let Some(ext) =
            configured_provider.filter(|id| *id != "openai" && *id != CC_USE_PROVIDER_KEY)
        {
            return Err(CodexConfigError::WriteError(format!(
                "Cannot enable coexist mode while model_provider is set to external provider '{ext}'. Switch Codex back to Official or use Custom Provider Only mode."
            )));
        }

        let backend_url = format!(
            "http://127.0.0.1:{}{}",
            proxy_port, CODEX_COEXIST_BACKEND_PATH
        );
        doc["openai_base_url"] = toml_edit::value(backend_url);
        doc.as_table_mut().remove(DEPRECATED_TOP_LEVEL_KEY);

        // Migrate off legacy pure takeover while keeping the `[model_providers.cc-use]`
        // table if historical SQLite threads still reference it.
        if doc
            .get("model_provider")
            .and_then(|item| item.as_str())
            == Some(CC_USE_PROVIDER_KEY)
        {
            doc.as_table_mut().remove("model_provider");
        }
        let keep_legacy = self
            .codex_dir()
            .is_some_and(has_legacy_cc_use_threads);
        if !keep_legacy {
            if let Some(providers) = doc
                .get_mut("model_providers")
                .and_then(|item| item.as_table_mut())
            {
                providers.remove(CC_USE_PROVIDER_KEY);
                if providers.is_empty() {
                    doc.as_table_mut().remove("model_providers");
                }
            }
        }

        // Preserve the user's current model choice when it exists in the merged catalog.
        let current_model = doc
            .get("model")
            .and_then(|item| item.as_str())
            .map(ToOwned::to_owned);
        let keep_current_model = current_model
            .as_deref()
            .is_some_and(|model| catalog_contains_model(merged_catalog, model));
        if !keep_current_model {
            if let Some(model) = default_model {
                doc["model"] = toml_edit::value(model);
                match catalog_default_reasoning_effort(merged_catalog, model) {
                    Some(effort) => doc["model_reasoning_effort"] = toml_edit::value(effort),
                    None => {
                        doc.as_table_mut().remove("model_reasoning_effort");
                    }
                }
            }
        }

        self.remember_original_model_catalog(&doc)?;
        self.write_model_catalog(merged_catalog)?;
        doc["model_catalog_json"] =
            toml_edit::value(self.model_catalog_path.to_string_lossy().to_string());

        write_atomic(&self.config_path, &doc.to_string())?;
        Ok(backup_path.unwrap_or_else(|| PathBuf::from("")))
    }

    pub fn matches_coexist_catalog(
        &self,
        proxy_port: u16,
        merged_catalog: &str,
    ) -> Result<bool, CodexConfigError> {
        let text = self.read_text()?;
        if text.trim().is_empty() {
            return Ok(false);
        }
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?;
        let expected_url = format!(
            "http://127.0.0.1:{}{}",
            proxy_port, CODEX_COEXIST_BACKEND_PATH
        );
        let configured_provider = doc.get("model_provider").and_then(|item| item.as_str());
        let provider_ok = configured_provider.is_none() || configured_provider == Some("openai");
        let base_url_ok = doc.get("openai_base_url").and_then(|item| item.as_str())
            == Some(expected_url.as_str());
        let no_deprecated = doc.get(DEPRECATED_TOP_LEVEL_KEY).is_none();
        let catalog_ok = self.is_our_model_catalog(&doc)
            && fs::read_to_string(&self.model_catalog_path)
                .map(|actual| actual == merged_catalog)
                .unwrap_or(false);
        Ok(provider_ok && base_url_ok && no_deprecated && catalog_ok)
    }

    fn takeover_with_optional_catalog(
        &self,
        session_token: &str,
        proxy_port: u16,
        model: &str,
        catalog: Option<&str>,
    ) -> Result<PathBuf, CodexConfigError> {
        // 1. 读取原配置文本
        let original_text = self.read_text()?;

        // 2. 备份(仅在尚未被接管时,避免把已接管状态覆盖成基线)
        let backup_path = {
            let is_taken = self.is_taken_over_inner(&original_text)?;
            if !is_taken && (self.config_path.exists() || self.auth_path.exists()) {
                Some(self.backup()?)
            } else {
                None
            }
        };

        // 3. 确保 ~/.codex 目录存在
        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)?;
        }

        // 4. 用 toml_edit 修改 config.toml(保留用户其他配置)
        let mut doc = if original_text.trim().is_empty() {
            DocumentMut::new()
        } else {
            original_text
                .parse::<DocumentMut>()
                .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?
        };

        // 5. 顶层字段
        // Clear coexist routing when explicitly entering pure takeover mode.
        if doc
            .get("openai_base_url")
            .and_then(|item| item.as_str())
            .is_some_and(is_cc_use_coexist_base_url)
        {
            doc.as_table_mut().remove("openai_base_url");
        }
        doc["model_provider"] = toml_edit::value(CC_USE_PROVIDER_KEY);
        doc["model"] = toml_edit::value(model);
        match catalog.and_then(|catalog| catalog_default_reasoning_effort(catalog, model)) {
            Some(effort) => doc["model_reasoning_effort"] = toml_edit::value(effort),
            None if catalog.is_some() => {
                doc.as_table_mut().remove("model_reasoning_effort");
            }
            None => doc["model_reasoning_effort"] = toml_edit::value("high"),
        }
        // `disable_response_storage` was removed in Codex 0.167; strip any leftover value.
        doc.as_table_mut().remove(DEPRECATED_TOP_LEVEL_KEY);
        let mut clear_catalog_state_after_write = false;
        if let Some(catalog) = catalog {
            self.remember_original_model_catalog(&doc)?;
            self.write_model_catalog(catalog)?;
            doc["model_catalog_json"] =
                toml_edit::value(self.model_catalog_path.to_string_lossy().to_string());
        } else if self.is_our_model_catalog(&doc) {
            self.restore_original_model_catalog(&mut doc)?;
            clear_catalog_state_after_write = true;
        }

        // 6. 确保 [model_providers] 存在
        if doc.get("model_providers").is_none() {
            doc["model_providers"] = toml_edit::table();
        }

        // 7. 写入 [model_providers.cc-use](含 experimental_bearer_token)
        if let Some(providers) = doc["model_providers"].as_table_mut() {
            let mut cc_use_table = toml_edit::Table::new();
            cc_use_table["name"] = toml_edit::value("CC Use");
            cc_use_table["base_url"] =
                toml_edit::value(format!("http://127.0.0.1:{}/v1", proxy_port));
            cc_use_table["wire_api"] = toml_edit::value("responses");
            cc_use_table["experimental_bearer_token"] = toml_edit::value(session_token);
            // Desktop only renders its model/reasoning controls for providers
            // that participate in the OpenAI auth surface. The provider-scoped
            // bearer token and base_url still keep requests on the cc-use proxy.
            cc_use_table["requires_openai_auth"] = toml_edit::value(true);
            providers[CC_USE_PROVIDER_KEY] = toml_edit::Item::Table(cc_use_table);
        }

        // 8. 原子写入 config.toml
        write_atomic(&self.config_path, &doc.to_string())?;
        if clear_catalog_state_after_write {
            let _ = fs::remove_file(&self.model_catalog_state_path);
        }

        Ok(backup_path.unwrap_or_else(|| PathBuf::from("")))
    }

    fn write_model_catalog(&self, catalog: &str) -> Result<(), CodexConfigError> {
        if let Some(parent) = self.model_catalog_path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic(&self.model_catalog_path, catalog)
    }

    fn is_our_model_catalog(&self, doc: &DocumentMut) -> bool {
        doc.get("model_catalog_json")
            .and_then(|item| item.as_str())
            .is_some_and(|path| Path::new(path) == self.model_catalog_path)
    }

    fn remember_original_model_catalog(&self, doc: &DocumentMut) -> Result<(), CodexConfigError> {
        if self.model_catalog_state_path.exists() || self.is_our_model_catalog(doc) {
            return Ok(());
        }
        if let Some(parent) = self.model_catalog_state_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let original = doc
            .get("model_catalog_json")
            .and_then(|item| item.as_str())
            .map(ToOwned::to_owned);
        let serialized = serde_json::to_string(&original)
            .map_err(|error| CodexConfigError::WriteError(error.to_string()))?;
        write_atomic(&self.model_catalog_state_path, &serialized)
    }

    fn restore_original_model_catalog(
        &self,
        doc: &mut DocumentMut,
    ) -> Result<(), CodexConfigError> {
        let original = if self.model_catalog_state_path.exists() {
            let text = fs::read_to_string(&self.model_catalog_state_path)?;
            serde_json::from_str::<Option<String>>(&text)
                .map_err(|error| CodexConfigError::ParseError(error.to_string()))?
        } else {
            None
        };
        match original {
            Some(path) => doc["model_catalog_json"] = toml_edit::value(path),
            None => {
                doc.as_table_mut().remove("model_catalog_json");
            }
        }
        Ok(())
    }

    /// 恢复配置:优先从最新备份还原 config.toml/auth.json;
    /// 无备份时移除 cc-use provider 并清空被覆写字段。
    /// 恢复:把 cc-use 覆写过的字段还原,其余一切保持当前状态。
    ///
    /// 不整份覆盖 config.toml。接管期间用户新增的 `[mcp_servers.*]`、插件、
    /// 项目信任只存在于当前文件里,用一份冻结的旧备份覆盖会静默丢掉它们 ——
    /// 备份只是「这些字段原来是什么值」的来源,不是回退目标。
    ///
    /// 也不动 auth.json:本应用从不写它,里面的登录凭据属于 Codex 自己,
    /// 用旧备份覆盖等于把用户此后的登录状态一起回退。
    pub fn restore(&self, backup_path: Option<&Path>) -> Result<(), CodexConfigError> {
        let original_text = self.read_text()?;
        if original_text.trim().is_empty() {
            self.cleanup_deepseek_runtime();
            return Ok(());
        }

        let mut doc = original_text
            .parse::<DocumentMut>()
            .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?;

        let snapshot = self.read_backup_config(backup_path);
        self.restore_overwritten_fields(&mut doc, snapshot.as_ref());

        write_atomic(&self.config_path, &doc.to_string())?;
        self.cleanup_deepseek_runtime();
        Ok(())
    }

    /// 读取用于回填的备份快照。读不出就当作「接管前没有这些键」处理。
    fn read_backup_config(&self, backup_path: Option<&Path>) -> Option<DocumentMut> {
        let dir = backup_path
            .map(Path::to_path_buf)
            .or_else(|| self.latest_backup_dir())?;
        let text = fs::read_to_string(dir.join("config.toml")).ok()?;
        text.parse::<DocumentMut>().ok()
    }

    fn cleanup_deepseek_runtime(&self) {
        let _ = fs::remove_file(&self.model_catalog_path);
        let _ = fs::remove_file(&self.model_catalog_state_path);
    }

    /// 把 cc-use 覆写过的键还原成快照里的值;快照里没有该键说明接管前就没有,
    /// 删除即可。其余字段一律不动。
    fn restore_overwritten_fields(&self, doc: &mut DocumentMut, snapshot: Option<&DocumentMut>) {
        let is_pure_takeover = doc
            .get("model_provider")
            .and_then(|item: &toml_edit::Item| item.as_str())
            == Some(CC_USE_PROVIDER_KEY);
        let is_coexist = doc
            .get("openai_base_url")
            .and_then(|item: &toml_edit::Item| item.as_str())
            .is_some_and(is_cc_use_coexist_base_url);
        let ours = is_pure_takeover || is_coexist;

        if ours {
            for key in OVERWRITTEN_TOP_LEVEL_KEYS {
                if *key == "openai_base_url" && !is_coexist {
                    let current_base = doc.get("openai_base_url").and_then(|item| item.as_str());
                    let should_restore_base =
                        current_base.is_none() || current_base.is_some_and(is_cc_use_coexist_base_url);
                    if !should_restore_base {
                        continue;
                    }
                }
                match snapshot.and_then(|snapshot| snapshot.get(key)) {
                    Some(item) => doc[*key] = item.clone(),
                    None => {
                        doc.as_table_mut().remove(key);
                    }
                }
            }
            // Never restore the deprecated `disable_response_storage` key.
            doc.as_table_mut().remove(DEPRECATED_TOP_LEVEL_KEY);
        }

        if self.is_our_model_catalog(doc) {
            match snapshot.and_then(|snapshot| snapshot.get("model_catalog_json")) {
                Some(item) => doc["model_catalog_json"] = item.clone(),
                None => {
                    doc.as_table_mut().remove("model_catalog_json");
                }
            }
        }

        let keep_legacy_table = self
            .codex_dir()
            .is_some_and(has_legacy_cc_use_threads);
        if !keep_legacy_table {
            if let Some(providers) = doc
                .get_mut("model_providers")
                .and_then(|item: &mut toml_edit::Item| item.as_table_mut())
            {
                providers.remove(CC_USE_PROVIDER_KEY);
                if providers.is_empty() {
                    doc.as_table_mut().remove("model_providers");
                }
            }
        }
    }

    /// 列出所有备份目录
    pub fn list_backups(&self) -> Result<Vec<PathBuf>, CodexConfigError> {
        if !self.backup_dir.exists() {
            return Ok(Vec::new());
        }

        let mut backups: Vec<PathBuf> = fs::read_dir(&self.backup_dir)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();

        backups.sort();
        backups.reverse(); // 最新的在前

        Ok(backups)
    }

    /// 检查是否已接管(内部版本,接受文本)
    fn is_taken_over_inner(&self, text: &str) -> Result<bool, CodexConfigError> {
        if text.trim().is_empty() {
            return Ok(false);
        }

        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?;

        let configured_provider = doc
            .get("model_provider")
            .and_then(|item: &toml_edit::Item| item.as_str());
        let has_provider = configured_provider == Some(CC_USE_PROVIDER_KEY);

        let has_provider_table = doc
            .get("model_providers")
            .and_then(|item: &toml_edit::Item| item.as_table())
            .and_then(|table| table.get(CC_USE_PROVIDER_KEY))
            .is_some();

        let is_coexist = (configured_provider.is_none() || configured_provider == Some("openai"))
            && doc
                .get("openai_base_url")
                .and_then(|item: &toml_edit::Item| item.as_str())
                .is_some_and(is_cc_use_coexist_base_url);

        Ok((has_provider && has_provider_table) || is_coexist)
    }

    /// 检查是否已接管
    pub fn is_taken_over(&self) -> Result<bool, CodexConfigError> {
        let text = self.read_text()?;
        self.is_taken_over_inner(&text)
    }

    /// config 是否已是「当前 token 的接管」。保留旧接口供兼容和测试使用。
    pub fn matches_takeover_token(&self, token: &str) -> Result<bool, CodexConfigError> {
        let text = self.read_text()?;
        if text.trim().is_empty() {
            return Ok(false);
        }
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?;
        let provider_table = doc
            .get("model_providers")
            .and_then(|item: &toml_edit::Item| item.as_table())
            .and_then(|table| table.get(CC_USE_PROVIDER_KEY))
            .and_then(|item: &toml_edit::Item| item.as_table());
        let bearer = provider_table
            .and_then(|table| table.get("experimental_bearer_token"))
            .and_then(|item: &toml_edit::Item| item.as_str());
        Ok(bearer == Some(token))
    }

    pub fn matches_takeover_profile(
        &self,
        token: &str,
        proxy_port: u16,
        model: &str,
        use_deepseek_catalog: bool,
    ) -> Result<bool, CodexConfigError> {
        self.matches_takeover_catalog(
            token,
            proxy_port,
            model,
            use_deepseek_catalog.then_some(DEEPSEEK_CODEX_CATALOG),
        )
    }

    pub fn matches_takeover_catalog(
        &self,
        token: &str,
        proxy_port: u16,
        model: &str,
        catalog: Option<&str>,
    ) -> Result<bool, CodexConfigError> {
        let text = self.read_text()?;
        if text.trim().is_empty() {
            return Ok(false);
        }
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| CodexConfigError::ParseError(format!("Invalid TOML: {}", e)))?;
        let provider_table = doc
            .get("model_providers")
            .and_then(|item| item.as_table())
            .and_then(|table| table.get(CC_USE_PROVIDER_KEY))
            .and_then(|item| item.as_table());
        let bearer = provider_table
            .and_then(|table| table.get("experimental_bearer_token"))
            .and_then(|item| item.as_str());
        let base_url = provider_table
            .and_then(|table| table.get("base_url"))
            .and_then(|item| item.as_str());
        let requires_openai_auth = provider_table
            .and_then(|table| table.get("requires_openai_auth"))
            .and_then(|item| item.as_bool());
        let configured_provider = doc.get("model_provider").and_then(|item| item.as_str());
        let wire_api = provider_table
            .and_then(|table| table.get("wire_api"))
            .and_then(|item| item.as_str());
        let provider_name = provider_table
            .and_then(|table| table.get("name"))
            .and_then(|item| item.as_str());
        let no_deprecated = doc.get(DEPRECATED_TOP_LEVEL_KEY).is_none();
        let no_coexist_url = doc
            .get("openai_base_url")
            .and_then(|item| item.as_str())
            .is_none_or(|url| !is_cc_use_coexist_base_url(url));
        let configured_model = doc.get("model").and_then(|item| item.as_str());
        let configured_reasoning_effort = doc
            .get("model_reasoning_effort")
            .and_then(|item| item.as_str());
        let expected_reasoning_effort = match catalog {
            Some(catalog) => catalog_default_reasoning_effort(catalog, model),
            None => Some("high".to_string()),
        };
        let catalog_matches = self.is_our_model_catalog(&doc) == catalog.is_some();
        let catalog_file_ready = match catalog {
            Some(expected) => fs::read_to_string(&self.model_catalog_path)
                .map(|actual| actual == expected)
                .unwrap_or(false),
            None => true,
        };
        let expected_base_url = format!("http://127.0.0.1:{}/v1", proxy_port);

        // A leftover cc-use table is not an active takeover. Every field owned
        // by takeover must match before reporting a route-only/no-config change.
        Ok(configured_provider == Some(CC_USE_PROVIDER_KEY)
            && wire_api == Some("responses")
            && provider_name == Some("CC Use")
            && no_deprecated
            && no_coexist_url
            && bearer == Some(token)
            && base_url == Some(expected_base_url.as_str())
            && requires_openai_auth == Some(true)
            && configured_model == Some(model)
            && configured_reasoning_effort == expected_reasoning_effort.as_deref()
            && catalog_matches
            && catalog_file_ready)
    }
}

impl DesktopConfigFiles for CodexConfigManager {
    fn files(&self) -> Vec<PathBuf> {
        vec![
            self.config_path.clone(),
            self.model_catalog_path.clone(),
            self.model_catalog_state_path.clone(),
        ]
    }
    fn inspect(&self) -> Result<ConfigFacts, String> {
        if !self
            .config_path
            .try_exists()
            .map_err(|_| "Cannot inspect Codex configuration file.".to_string())?
        {
            return Ok(ConfigFacts {
                status: DesktopConnectionStatus::NotFound,
                token: None,
                codex_mode: None,
                external_provider: None,
                legacy_history_kept: false,
            });
        }
        let text = fs::read_to_string(&self.config_path).map_err(|_| {
            "Cannot read Codex configuration. Check file access and retry.".to_string()
        })?;
        let doc = text.parse::<DocumentMut>().map_err(|_| {
            "Codex configuration contains invalid TOML. Repair it and retry.".to_string()
        })?;
        let configured_provider = doc.get("model_provider").and_then(|item| item.as_str());
        let has_cc_use_table = doc
            .get("model_providers")
            .and_then(|item| item.get(CC_USE_PROVIDER_KEY))
            .is_some();
        let legacy_history_kept =
            has_cc_use_table && self.codex_dir().is_some_and(has_legacy_cc_use_threads);

        if configured_provider == Some(CC_USE_PROVIDER_KEY) {
            let token = doc
                .get("model_providers")
                .and_then(|item| item.get(CC_USE_PROVIDER_KEY))
                .and_then(|item| item.get("experimental_bearer_token"))
                .and_then(|item| item.as_str())
                .map(str::to_owned);
            return Ok(ConfigFacts {
                status: if has_cc_use_table {
                    DesktopConnectionStatus::TakenOver
                } else {
                    DesktopConnectionStatus::Unknown
                },
                token,
                codex_mode: Some(CodexAccessMode::Takeover),
                external_provider: None,
                legacy_history_kept,
            });
        }

        let is_coexist = (configured_provider.is_none() || configured_provider == Some("openai"))
            && doc
                .get("openai_base_url")
                .and_then(|item| item.as_str())
                .is_some_and(is_cc_use_coexist_base_url);
        if is_coexist {
            return Ok(ConfigFacts {
                status: DesktopConnectionStatus::TakenOver,
                token: None,
                codex_mode: Some(CodexAccessMode::Coexist),
                external_provider: None,
                legacy_history_kept,
            });
        }

        let external_provider = configured_provider
            .filter(|id| *id != "openai" && *id != CC_USE_PROVIDER_KEY)
            .map(str::to_owned);
        Ok(ConfigFacts {
            status: DesktopConnectionStatus::Official,
            token: None,
            codex_mode: None,
            external_provider,
            legacy_history_kept,
        })
    }
}

impl Default for CodexConfigManager {
    fn default() -> Self {
        Self::new().expect("Failed to create CodexConfigManager")
    }
}

/// 原子写入文件(临时文件 + rename)
fn write_atomic(path: &Path, content: &str) -> Result<(), CodexConfigError> {
    let temp_path = path.with_extension("cc-use.tmp");

    fs::write(&temp_path, content)
        .map_err(|e| CodexConfigError::WriteError(format!("Failed to write temp file: {}", e)))?;

    fs::rename(&temp_path, path)
        .map_err(|e| CodexConfigError::WriteError(format!("Failed to rename temp file: {}", e)))?;

    Ok(())
}

// ── Tauri commands ──

use super::desktop_connection::{
    self, CodexAccessMode, ConfigFacts, DesktopChangeSource, DesktopClientKind,
    DesktopConfigFiles, DesktopConnectionStatus, DesktopOperationResult,
};
use crate::db::Database;
use crate::shared_runtime::{CODEX_COEXIST_MODELS_SETTING_KEY, CODEX_TAKEOVER_MODE_SETTING_KEY};
use std::sync::{Arc, Mutex};
use tauri::State;

#[tauri::command]
pub fn codex_config_read() -> Result<String, String> {
    let mgr = CodexConfigManager::new().map_err(|e| e.to_string())?;
    let config = mgr.read().map_err(|e| e.to_string())?;
    toml::to_string_pretty(&config).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn codex_config_is_taken_over() -> Result<bool, String> {
    let mgr = CodexConfigManager::new().map_err(|e| e.to_string())?;
    mgr.is_taken_over().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn codex_config_takeover(
    db: State<'_, Arc<Mutex<Database>>>,
    provider_id: String,
    api_key_id: String,
) -> Result<String, String> {
    codex_config_takeover_inner(db.inner(), provider_id, api_key_id).await
}

pub async fn codex_config_takeover_inner(
    db: &Arc<Mutex<Database>>,
    provider_id: String,
    api_key_id: String,
) -> Result<String, String> {
    codex_config_apply_inner(db, provider_id, api_key_id)
        .await?
        .legacy_message()
}

pub fn codex_config_restore_typed(
    db: &Arc<Mutex<Database>>,
) -> Result<DesktopOperationResult, String> {
    let mgr =
        CodexConfigManager::new().map_err(|_| "Cannot locate Codex configuration.".to_string())?;
    let db = db
        .lock()
        .map_err(|_| "Desktop database is unavailable.".to_string())?;
    desktop_connection::restore_with_config(&db, DesktopClientKind::Codex, &mgr, || {
        mgr.restore(None)
            .map_err(|_| "Cannot restore Codex configuration files. Check file access.".to_string())?;
        let _ = db.settings_delete_value(CODEX_COEXIST_MODELS_SETTING_KEY);
        Ok(())
    })
}

pub async fn codex_config_apply_inner(
    db: &Arc<Mutex<Database>>,
    provider_id: String,
    api_key_id: String,
) -> Result<DesktopOperationResult, String> {
    codex_config_apply_with_profile_inner(db, provider_id, api_key_id, None).await
}

pub async fn codex_config_apply_with_profile_inner(
    db: &Arc<Mutex<Database>>,
    provider_id: String,
    api_key_id: String,
    client_profile_id: Option<String>,
) -> Result<DesktopOperationResult, String> {
    let mgr =
        CodexConfigManager::new().map_err(|_| "Cannot locate Codex configuration.".to_string())?;
    let (provider, api_key, profile) = {
        let db = db
            .lock()
            .map_err(|_| "Desktop database is unavailable.".to_string())?;
        desktop_connection::validate_route_with_profile(
            &db,
            DesktopClientKind::Codex,
            &provider_id,
            &api_key_id,
            client_profile_id.as_deref(),
        )?
    };

    let snapshot = crate::services::model_catalog::effective_catalog_with_profile(
        db,
        &provider,
        &api_key,
        "codex",
        profile.as_ref(),
        None,
    )
    .await
    .map_err(|_| {
        "Cannot obtain the Codex model catalog. Check the route or its cached catalog and retry."
            .to_string()
    })?;
    let effective = snapshot.catalog;
    let configured_models = effective["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry["id"].as_str()?.to_string();
            let display_name = entry["display_name"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| model_display_name(&id));
            let meta = crate::shared_runtime::model_mapping::extract_model_metadata(entry);
            Some(crate::shared_runtime::model_mapping::ClientModel {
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
        .collect::<Vec<_>>();
    let model_ids = configured_models
        .iter()
        .map(|model| model.id.clone())
        .collect::<Vec<_>>();
    if model_ids.is_empty() {
        return Err(
            "该供应商尚未保存模型清单，请先在供应商「模型清单」中维护模型后再应用".to_string(),
        );
    }
    let mapping_str = profile
        .as_ref()
        .map(|p| p.model_config.as_deref())
        .unwrap_or(api_key.model_mapping.as_deref());
    let default_model =
        crate::shared_runtime::model_mapping::client_default_model(mapping_str, "codex");
    if default_model
        .as_ref()
        .is_some_and(|model| !model_ids.contains(model))
    {
        return Err("默认模型不在供应商模型清单中，请在方案配置中重新选择".to_string());
    }
    let codex_model = default_model
        .or_else(|| select_default_codex_model(&model_ids))
        .ok_or("该供应商尚未保存模型清单，请先在供应商「模型清单」中维护模型后再应用")?;
    let catalog = build_configured_codex_catalog(&provider.name, &configured_models)?;
    let catalog = preserve_provider_catalog_capabilities(&catalog, &effective)?;

    let db = db
        .lock()
        .map_err(|_| "Desktop database is unavailable.".to_string())?;
    // Catalog retrieval awaits without a DB lock; reject a concurrent key/provider/profile
    // edit instead of applying a catalog prepared for a different configuration.
    let (current_provider, current_key, current_profile) =
        desktop_connection::validate_route_with_profile(
            &db,
            DesktopClientKind::Codex,
            &provider_id,
            &api_key_id,
            client_profile_id.as_deref(),
        )?;
    if current_provider.name != provider.name
        || current_provider.base_url != provider.base_url
        || current_provider.http_proxy != provider.http_proxy
        || current_provider.request_headers != provider.request_headers
        || current_provider.request_adapter != provider.request_adapter
        || current_key.model_mapping != api_key.model_mapping
        || current_key.client_configs != api_key.client_configs
        || current_key.value != api_key.value
        || current_profile
            .as_ref()
            .map(|p| (&p.model_config, &p.connection_config))
            != profile
                .as_ref()
                .map(|p| (&p.model_config, &p.connection_config))
    {
        return Err(
            "The selected route changed while loading its catalog. Select it again and retry."
                .into(),
        );
    }

    let mode = match db
        .settings_get_value(CODEX_TAKEOVER_MODE_SETTING_KEY)
        .ok()
        .flatten()
        .as_deref()
    {
        Some("takeover") => CodexAccessMode::Takeover,
        _ => CodexAccessMode::Coexist,
    };

    match mode {
        CodexAccessMode::Coexist => {
            let official_models = mgr
                .codex_dir()
                .map(read_official_codex_models)
                .unwrap_or_default();
            let coexist = build_coexist_codex_catalog_with_provider(
                official_models,
                &catalog,
                &provider.name,
            )?;
            let coexist_models_json = serde_json::to_string(&coexist.model_slug_map)
                .map_err(|_| "Cannot encode Codex model routing map.".to_string())?;
            let effective_default_model = coexist
                .model_slug_map
                .iter()
                .find(|(_, orig)| *orig == &codex_model)
                .or_else(|| {
                    coexist
                        .model_slug_map
                        .iter()
                        .find(|(_, orig)| orig.eq_ignore_ascii_case(&codex_model))
                })
                .map(|(exposed, _)| exposed.clone())
                .unwrap_or_else(|| codex_model.clone());
            desktop_connection::apply_with_config_and_profile(
                &db,
                DesktopClientKind::Codex,
                &provider_id,
                &api_key_id,
                client_profile_id.as_deref(),
                DesktopChangeSource::User,
                &mgr,
                Some(model_ids.len()),
                |_token, port| {
                    db.settings_set_value(CODEX_COEXIST_MODELS_SETTING_KEY, &coexist_models_json)
                        .map_err(|_| "Cannot save Codex model routing list.".to_string())?;
                    if !mgr
                        .matches_coexist_catalog(port, &coexist.merged_catalog_json)
                        .map_err(|_| {
                            "Cannot compare Codex configuration. Check the config file and retry."
                                .to_string()
                        })?
                    {
                        mgr.apply_coexist(
                            port,
                            Some(&effective_default_model),
                            &coexist.merged_catalog_json,
                        )
                        .map_err(|_| {
                            "Cannot write Codex configuration or model catalog. Check file access and retry.".to_string()
                        })?;
                    }
                    Ok(())
                },
            )
        }
        CodexAccessMode::Takeover => {
            let identity_map: std::collections::BTreeMap<String, String> = model_ids
                .iter()
                .map(|id| (id.clone(), id.clone()))
                .collect();
            let coexist_models_json = serde_json::to_string(&identity_map)
                .map_err(|_| "Cannot encode Codex model routing map.".to_string())?;
            codex_apply_with_catalog_and_models(
                &db,
                &mgr,
                &provider_id,
                &api_key_id,
                client_profile_id.as_deref(),
                &codex_model,
                &catalog,
                model_ids.len(),
                Some(&coexist_models_json),
            )
        }
    }
}

#[allow(dead_code)]
pub(crate) fn codex_apply_with_catalog(
    db: &Database,
    mgr: &CodexConfigManager,
    provider_id: &str,
    api_key_id: &str,
    model: &str,
    catalog: &str,
    model_count: usize,
) -> Result<DesktopOperationResult, String> {
    codex_apply_with_catalog_and_profile(
        db,
        mgr,
        provider_id,
        api_key_id,
        None,
        model,
        catalog,
        model_count,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn codex_apply_with_catalog_and_profile(
    db: &Database,
    mgr: &CodexConfigManager,
    provider_id: &str,
    api_key_id: &str,
    client_profile_id: Option<&str>,
    model: &str,
    catalog: &str,
    model_count: usize,
) -> Result<DesktopOperationResult, String> {
    codex_apply_with_catalog_and_models(
        db,
        mgr,
        provider_id,
        api_key_id,
        client_profile_id,
        model,
        catalog,
        model_count,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn codex_apply_with_catalog_and_models(
    db: &Database,
    mgr: &CodexConfigManager,
    provider_id: &str,
    api_key_id: &str,
    client_profile_id: Option<&str>,
    model: &str,
    catalog: &str,
    model_count: usize,
    coexist_models_json: Option<&str>,
) -> Result<DesktopOperationResult, String> {
    desktop_connection::apply_with_config_and_profile(
        db,
        DesktopClientKind::Codex,
        provider_id,
        api_key_id,
        client_profile_id,
        DesktopChangeSource::User,
        mgr,
        Some(model_count),
        |token, port| {
            if let Some(models_json) = coexist_models_json {
                db.settings_set_value(CODEX_COEXIST_MODELS_SETTING_KEY, models_json)
                    .map_err(|_| "Cannot save Codex model routing list.".to_string())?;
            }
            if !mgr
                .matches_takeover_catalog(token, port, model, Some(catalog))
                .map_err(|_| {
                    "Cannot compare Codex configuration. Check the config file and retry."
                        .to_string()
                })?
            {
                mgr.takeover_with_catalog(token, port, model, catalog)
                    .map_err(|_| "Cannot write Codex configuration or model catalog. Check file access and retry.".to_string())?;
            }
            Ok(())
        },
    )
}

#[tauri::command]
pub fn codex_config_restore(db: State<'_, Arc<Mutex<Database>>>) -> Result<String, String> {
    codex_config_restore_inner(db.inner())
}

pub fn codex_config_restore_inner(db: &Arc<Mutex<Database>>) -> Result<String, String> {
    codex_config_restore_typed(db)?.legacy_message()
}

#[tauri::command]
pub fn codex_config_list_backups() -> Result<Vec<String>, String> {
    let mgr = CodexConfigManager::new().map_err(|e| e.to_string())?;
    let backups = mgr.list_backups().map_err(|e| e.to_string())?;
    Ok(backups.iter().map(|p| p.display().to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn configured_model_catalog_keeps_client_ids_and_labels_independent_of_aliases() {
        let mapping = serde_json::json!({"version":2,"clients":{"codex":{
            "models":[{"id":"visible-model","displayName":"My model"}],
            "upstream":{"model":"actual-model"}
        }}})
        .to_string();
        let models =
            crate::shared_runtime::model_mapping::client_models(Some(&mapping), "codex-app");
        let catalog = build_configured_codex_catalog("Example", &models).unwrap();
        let catalog: serde_json::Value = serde_json::from_str(&catalog).unwrap();
        assert_eq!(catalog["models"][0]["slug"], "visible-model");
        assert_eq!(catalog["models"][0]["display_name"], "My model");
        assert!(!catalog.to_string().contains("actual-model"));
    }

    #[test]
    fn configured_model_catalog_applies_image_context_and_reasoning_efforts() {
        let models = vec![crate::shared_runtime::model_mapping::ClientModel {
            id: "gpt-5".into(),
            display_name: "GPT-5".into(),
            context_window: Some(400_000),
            max_output_tokens: Some(128_000),
            supports_image: Some(true),
            supports_reasoning: Some(true),
            reasoning_efforts: Some(vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "max".into(),
            ]),
            api: None,
        }];
        let catalog = build_configured_codex_catalog("OpenAI", &models).unwrap();
        let json: serde_json::Value = serde_json::from_str(&catalog).unwrap();
        let entry = &json["models"][0];
        assert_eq!(entry["context_window"], 400_000);
        assert_eq!(entry["max_context_window"], 400_000);
        assert_eq!(
            entry["input_modalities"],
            serde_json::json!(["text", "image"])
        );
        assert_eq!(entry["default_reasoning_level"], "high");
        assert_eq!(
            entry["supported_reasoning_levels"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
    }

    #[test]
    fn generated_catalog_keeps_real_model_ids_and_deepseek_efforts() {
        let ids = vec![
            "deepseek-v4-flash".to_string(),
            "deepseek-v4-pro".to_string(),
        ];
        let catalog = build_codex_model_catalog("DeepSeek", &ids).unwrap();
        let json: serde_json::Value = serde_json::from_str(&catalog).unwrap();
        let models = json["models"].as_array().unwrap();

        assert_eq!(models[0]["slug"], "deepseek-v4-flash");
        assert_eq!(models[1]["slug"], "deepseek-v4-pro");
        assert_eq!(models[0]["context_window"], 1_000_000);
        assert_eq!(models[0]["default_reasoning_level"], "high");
        assert_eq!(models[0]["supported_reasoning_levels"][0]["effort"], "low");
        assert_eq!(models[0]["supported_reasoning_levels"][1]["effort"], "high");
        assert_eq!(
            models[0]["supported_reasoning_levels"][2]["effort"],
            "xhigh"
        );
        assert_eq!(models[1]["supported_reasoning_levels"][0]["effort"], "high");
        assert_eq!(
            models[1]["supported_reasoning_levels"][1]["effort"],
            "xhigh"
        );
    }

    #[test]
    fn generated_catalog_does_not_invent_reasoning_for_unknown_models() {
        let catalog = build_codex_model_catalog("Example", &["vendor-chat".to_string()]).unwrap();
        let json: serde_json::Value = serde_json::from_str(&catalog).unwrap();
        let model = &json["models"][0];

        assert_eq!(model["slug"], "vendor-chat");
        assert_eq!(model["supported_reasoning_levels"], serde_json::json!([]));
        assert!(model.get("default_reasoning_level").is_none());
    }

    #[test]
    fn namespaced_deepseek_models_keep_their_slug_and_capabilities() {
        let catalog =
            build_codex_model_catalog("OpenRouter", &["deepseek/deepseek-v4-pro".to_string()])
                .unwrap();
        let json: serde_json::Value = serde_json::from_str(&catalog).unwrap();
        let model = &json["models"][0];

        assert_eq!(model["slug"], "deepseek/deepseek-v4-pro");
        assert_eq!(model["default_reasoning_level"], "high");
        assert_eq!(model["supported_reasoning_levels"][1]["effort"], "xhigh");
    }

    #[test]
    fn default_model_prefers_current_deepseek_flash_without_aliasing() {
        let ids = vec![
            "deepseek-v4-pro".to_string(),
            "deepseek-v4-flash".to_string(),
        ];
        assert_eq!(
            select_default_codex_model(&ids).as_deref(),
            Some("deepseek-v4-flash")
        );
    }

    #[test]
    fn deepseek_fallback_contains_current_official_models() {
        assert_eq!(
            deepseek_fallback_model_ids(),
            vec![
                "deepseek-v4-flash".to_string(),
                "deepseek-v4-pro".to_string()
            ]
        );
    }

    #[test]
    fn official_deepseek_detection_uses_only_the_api_host() {
        assert!(is_official_deepseek_base_url(
            "https://api.deepseek.com/anthropic"
        ));
        assert!(is_official_deepseek_base_url("https://API.DEEPSEEK.COM/v1"));
        assert!(!is_official_deepseek_base_url(
            "https://gateway.example.com/v1"
        ));
        assert!(!is_official_deepseek_base_url("not-a-url"));
    }

    fn create_test_manager() -> (CodexConfigManager, TempDir) {
        let temp_dir = TempDir::new().unwrap();
        let config_path = temp_dir.path().join(".codex").join("config.toml");
        let auth_path = temp_dir.path().join(".codex").join("auth.json");
        let backup_dir = temp_dir
            .path()
            .join(".cc-use")
            .join("backups")
            .join("codex");
        let runtime_dir = temp_dir.path().join(".cc-use").join("runtime");

        let manager = CodexConfigManager {
            config_path,
            auth_path,
            backup_dir,
            model_catalog_path: runtime_dir.join("codex-deepseek-models.json"),
            model_catalog_state_path: runtime_dir.join("codex-model-catalog-state.json"),
        };

        (manager, temp_dir)
    }

    #[test]
    fn test_takeover_writes_bearer_token_into_config() {
        let (manager, _temp) = create_test_manager();

        manager.takeover("session-abc123", 22345).unwrap();

        let text = fs::read_to_string(&manager.config_path).unwrap();
        assert!(text.contains("model_provider = \"cc-use\""));
        assert!(text.contains("model = \"gpt-5.5\""));
        assert!(!text.contains("disable_response_storage"));
        assert!(text.contains("[model_providers.cc-use]"));
        assert!(text.contains("base_url = \"http://127.0.0.1:22345/v1\""));
        assert!(text.contains("wire_api = \"responses\""));
        assert!(text.contains("experimental_bearer_token = \"session-abc123\""));
        assert!(text.contains("requires_openai_auth = true"));
    }

    #[test]
    fn test_takeover_does_not_touch_auth_json() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.auth_path.parent().unwrap()).unwrap();
        let original_auth = r#"{
  "auth_mode": "chatgpt",
  "OPENAI_API_KEY": null,
  "tokens": { "access_token": "real-oauth" },
  "last_refresh": "2026-06-26T00:00:00Z"
}"#;
        fs::write(&manager.auth_path, original_auth).unwrap();

        manager.takeover("session-keep", 22345).unwrap();

        assert_eq!(
            fs::read_to_string(&manager.auth_path).unwrap(),
            original_auth
        );
        let cfg = fs::read_to_string(&manager.config_path).unwrap();
        assert!(cfg.contains("experimental_bearer_token = \"session-keep\""));
        assert!(cfg.contains("requires_openai_auth = true"));
    }

    #[test]
    fn test_matches_takeover_token() {
        let (manager, _temp) = create_test_manager();
        manager.takeover("session-fixed", 22345).unwrap();

        assert!(manager.matches_takeover_token("session-fixed").unwrap());
        assert!(!manager.matches_takeover_token("session-other").unwrap());
    }

    #[test]
    fn test_deepseek_takeover_writes_managed_catalog_and_restores_previous_catalog() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        fs::write(
            &manager.config_path,
            "model_catalog_json = \"/custom/models.json\"\n",
        )
        .unwrap();

        manager
            .takeover_with_profile("session-deepseek", 22345, DEEPSEEK_CODEX_MODEL, true)
            .unwrap();

        let deepseek_config = fs::read_to_string(&manager.config_path).unwrap();
        assert!(deepseek_config.contains("model = \"deepseek-v4-flash\""));
        assert!(deepseek_config.contains("model_reasoning_effort = \"high\""));
        assert!(deepseek_config.contains(manager.model_catalog_path.to_string_lossy().as_ref()));
        let catalog = fs::read_to_string(&manager.model_catalog_path).unwrap();
        assert!(catalog.contains("\"slug\": \"deepseek-v4-flash\""));
        assert!(manager
            .matches_takeover_profile("session-deepseek", 22345, DEEPSEEK_CODEX_MODEL, true,)
            .unwrap());
        fs::remove_file(&manager.model_catalog_path).unwrap();
        assert!(!manager
            .matches_takeover_profile("session-deepseek", 22345, DEEPSEEK_CODEX_MODEL, true,)
            .unwrap());

        manager
            .takeover_with_profile("session-deepseek", 22345, DEFAULT_CODEX_MODEL, false)
            .unwrap();
        let normal_config = fs::read_to_string(&manager.config_path).unwrap();
        assert!(normal_config.contains("model_catalog_json = \"/custom/models.json\""));
        assert!(!manager.model_catalog_state_path.exists());
    }

    #[test]
    fn test_takeover_preserves_other_config_file_content() {
        let (manager, _temp) = create_test_manager();

        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        let original = r#"
some_other_field = "value"

[mcp_servers.node_repl]
command = "/x/node_repl"
"#;
        fs::write(&manager.config_path, original).unwrap();

        manager.takeover("session-abc", 12345).unwrap();

        let text = fs::read_to_string(&manager.config_path).unwrap();
        assert!(text.contains("some_other_field"));
        assert!(text.contains("[mcp_servers.node_repl]"));
        assert!(text.contains("[model_providers.cc-use]"));
        assert!(text.contains("experimental_bearer_token"));
    }

    #[test]
    fn test_restore_strips_cc_use_when_no_prior_config() {
        let (manager, _temp) = create_test_manager();

        manager.takeover("session-abc", 12345).unwrap();
        assert!(manager.is_taken_over().unwrap());

        manager.restore(None).unwrap();

        let text = fs::read_to_string(&manager.config_path).unwrap();
        assert!(!text.contains("model_provider = \"cc-use\""));
        assert!(!text.contains("[model_providers.cc-use]"));
        assert!(!text.contains("model = \"gpt-5.5\""));
        assert!(!text.contains("requires_openai_auth"));
    }

    #[test]
    fn test_backup_and_restore_roundtrip() {
        let (manager, _temp) = create_test_manager();

        // 原始 config.toml
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        let original_config = "model_provider = \"openai\"\n";
        fs::write(&manager.config_path, original_config).unwrap();
        let original_auth = r#"{"tokens":{"id_token":"oauth"}}"#;
        fs::write(&manager.auth_path, original_auth).unwrap();

        // 接管(自动备份)
        manager.takeover("session-xyz", 22345).unwrap();
        assert!(fs::read_to_string(&manager.config_path)
            .unwrap()
            .contains("experimental_bearer_token = \"session-xyz\""));

        // 恢复:被覆写的字段回到接管前的值
        manager.restore(None).unwrap();

        assert_eq!(
            fs::read_to_string(&manager.config_path).unwrap(),
            original_config
        );
        // auth.json 从未被本应用写过,恢复不碰它。
        assert_eq!(
            fs::read_to_string(&manager.auth_path).unwrap(),
            original_auth
        );
    }

    /// 本次修复的核心回归:接管期间新增的 MCP / 插件 / 项目信任只存在于当前
    /// 文件里,恢复不能把它们一起丢掉。
    #[test]
    fn test_restore_keeps_config_added_while_taken_over() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        fs::write(
            &manager.config_path,
            "model_provider = \"openai\"\nmodel = \"gpt-6-astra\"\n",
        )
        .unwrap();

        manager.takeover("session-xyz", 22345).unwrap();

        // 接管期间用户自己往 config.toml 里加的东西。
        let mut taken_over = fs::read_to_string(&manager.config_path).unwrap();
        taken_over.push_str(
            "\n[mcp_servers.apifox]\nurl = \"https://api.apifox.com/mcp\"\n\n             [plugins.\"code-review\"]\nenabled = true\n\n             [projects.\"/Users/me/proj\"]\ntrust_level = \"trusted\"\n",
        );
        fs::write(&manager.config_path, &taken_over).unwrap();

        manager.restore(None).unwrap();

        let text = fs::read_to_string(&manager.config_path).unwrap();
        assert!(text.contains("[mcp_servers.apifox]"), "{}", text);
        assert!(text.contains("[plugins.\"code-review\"]"), "{}", text);
        assert!(text.contains("trust_level = \"trusted\""), "{}", text);
        // 被覆写的字段仍然还原成接管前的值。
        assert!(text.contains("model_provider = \"openai\""), "{}", text);
        assert!(text.contains("model = \"gpt-6-astra\""), "{}", text);
        assert!(!text.contains("model_providers.cc-use"), "{}", text);
    }

    /// 接管期间用户改过的 auth.json 不能被旧备份覆盖 —— 那里面是登录凭据。
    #[test]
    fn test_restore_never_reverts_auth_json() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        fs::write(&manager.config_path, "model_provider = \"openai\"\n").unwrap();
        fs::write(&manager.auth_path, r#"{"tokens":{"id_token":"old"}}"#).unwrap();

        manager.takeover("session-xyz", 22345).unwrap();
        // Codex 自己刷新了登录凭据。
        fs::write(&manager.auth_path, r#"{"tokens":{"id_token":"refreshed"}}"#).unwrap();

        manager.restore(None).unwrap();

        assert_eq!(
            fs::read_to_string(&manager.auth_path).unwrap(),
            r#"{"tokens":{"id_token":"refreshed"}}"#
        );
    }

    /// 未被接管的文件不该被「恢复」改动。
    #[test]
    fn test_restore_leaves_a_foreign_config_untouched() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        let foreign = "model_provider = \"openai\"\nmodel = \"gpt-6-astra\"\n\n                       [mcp_servers.dbx]\ncommand = \"node\"\n";
        fs::write(&manager.config_path, foreign).unwrap();

        manager.restore(None).unwrap();

        assert_eq!(fs::read_to_string(&manager.config_path).unwrap(), foreign);
    }

    #[test]
    fn test_restore_without_backup_leaves_auth_json_alone() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        fs::write(
            &manager.config_path,
            r#"
model_provider = "cc-use"

[model_providers.cc-use]
experimental_bearer_token = "session-old"
"#,
        )
        .unwrap();
        let original_auth = r#"{"OPENAI_API_KEY":"sk-real-user-key"}"#;
        fs::write(&manager.auth_path, original_auth).unwrap();

        manager
            .restore(Some(manager.backup_dir.join("missing").as_path()))
            .unwrap();

        assert_eq!(
            fs::read_to_string(&manager.auth_path).unwrap(),
            original_auth
        );
    }

    #[test]
    fn test_is_taken_over() {
        let (manager, _temp) = create_test_manager();

        assert!(!manager.is_taken_over().unwrap());

        manager.takeover("session-abc", 12345).unwrap();
        assert!(manager.is_taken_over().unwrap());

        manager.restore(None).unwrap();
        assert!(!manager.is_taken_over().unwrap());
    }

    #[test]
    fn test_coexist_merges_catalog_and_keeps_official_model_choice() {
        let (manager, _temp) = create_test_manager();
        let codex_dir = manager.config_path.parent().unwrap();
        fs::create_dir_all(codex_dir).unwrap();
        fs::write(
            &manager.config_path,
            "model = \"gpt-6.3-astra\"\ndisable_response_storage = true\n",
        )
        .unwrap();

        let official = vec![serde_json::json!({
            "slug": "gpt-6.3-astra",
            "display_name": "GPT-6.3 Astra",
            "visibility": "list",
            "priority": 1
        })];
        let custom = build_codex_model_catalog("DeepSeek", &["deepseek-v4-flash".into()]).unwrap();
        let merged = build_coexist_codex_catalog(official, &custom).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&merged).unwrap();
        let models = parsed["models"].as_array().unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0]["slug"], "gpt-6.3-astra");
        assert_eq!(models[1]["slug"], "deepseek-v4-flash");
        assert_eq!(models[1]["priority"], 2);
        assert_eq!(models[1]["prefer_websockets"], false);

        manager
            .apply_coexist(22345, Some("deepseek-v4-flash"), &merged)
            .unwrap();
        let text = fs::read_to_string(&manager.config_path).unwrap();
        assert!(text.contains("openai_base_url = \"http://127.0.0.1:22345/backend-api/codex\""));
        assert!(text.contains("model = \"gpt-6.3-astra\""));
        assert!(!text.contains("disable_response_storage"));
        assert!(!text.contains("model_provider = \"cc-use\""));
        assert!(manager
            .matches_coexist_catalog(22345, &merged)
            .unwrap());

        let facts = manager.inspect().unwrap();
        assert_eq!(facts.status, DesktopConnectionStatus::TakenOver);
        assert_eq!(facts.codex_mode, Some(CodexAccessMode::Coexist));
        assert!(facts.token.is_none());

        manager.restore(None).unwrap();
        let restored = fs::read_to_string(&manager.config_path).unwrap();
        assert!(!restored.contains("openai_base_url"));
        assert!(restored.contains("model = \"gpt-6.3-astra\""));
    }

    #[test]
    fn test_coexist_disambiguates_colliding_models_without_dropping_official() {
        let official = vec![
            serde_json::json!({
                "slug": "gpt-6.2-astra",
                "display_name": "GPT-6.2-Astra",
                "visibility": "list",
                "priority": 1
            }),
            serde_json::json!({
                "slug": "gpt-6.3-astra",
                "display_name": "GPT-6.3-Astra",
                "visibility": "list",
                "priority": 2
            }),
        ];
        let custom = build_codex_model_catalog(
            "AgentRouter",
            &[
                "gpt-6.2-astra".into(),
                "GPT-6.3-Astra".into(),
                "deepseek-v4-flash".into(),
            ],
        )
        .unwrap();

        let built =
            build_coexist_codex_catalog_with_provider(official, &custom, "AgentRouter").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&built.merged_catalog_json).unwrap();
        let models = parsed["models"].as_array().unwrap();
        assert_eq!(models.len(), 5);
        assert_eq!(models[0]["slug"], "gpt-6.2-astra");
        assert_eq!(models[0]["display_name"], "GPT-6.2-Astra");
        assert_eq!(models[1]["slug"], "gpt-6.3-astra");
        assert_eq!(models[1]["display_name"], "GPT-6.3-Astra");

        assert_eq!(models[2]["slug"], "cc-use/gpt-6.2-astra");
        assert!(models[2]["display_name"]
            .as_str()
            .unwrap()
            .contains("AgentRouter"));
        assert_eq!(models[3]["slug"], "cc-use/GPT-6.3-Astra");
        assert!(models[3]["display_name"]
            .as_str()
            .unwrap()
            .contains("AgentRouter"));
        assert_eq!(models[4]["slug"], "deepseek-v4-flash");
        assert_eq!(models[4]["display_name"], "DeepSeek V4 Flash");

        assert_eq!(
            built.model_slug_map.get("cc-use/gpt-6.2-astra").map(String::as_str),
            Some("gpt-6.2-astra")
        );
        assert_eq!(
            built.model_slug_map.get("cc-use/GPT-6.3-Astra").map(String::as_str),
            Some("GPT-6.3-Astra")
        );
        assert_eq!(
            built.model_slug_map.get("deepseek-v4-flash").map(String::as_str),
            Some("deepseek-v4-flash")
        );
        assert!(!built.model_slug_map.contains_key("gpt-6.2-astra"));
    }

    #[test]
    fn test_restore_keeps_cc_use_table_when_legacy_threads_exist() {
        let (manager, _temp) = create_test_manager();
        let codex_dir = manager.config_path.parent().unwrap();
        fs::create_dir_all(codex_dir).unwrap();
        let db_path = codex_dir.join("state_5.sqlite");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, model_provider TEXT NOT NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO threads (id, model_provider) VALUES ('t1', 'cc-use')",
            [],
        )
        .unwrap();
        drop(conn);

        manager.takeover("session-legacy", 22345).unwrap();
        manager.restore(None).unwrap();

        let text = fs::read_to_string(&manager.config_path).unwrap();
        assert!(!text.contains("model_provider = \"cc-use\""));
        assert!(text.contains("[model_providers.cc-use]"));
        let facts = manager.inspect().unwrap();
        assert_eq!(facts.status, DesktopConnectionStatus::Official);
        assert!(facts.legacy_history_kept);
    }

    #[test]
    fn test_inspect_reports_external_custom_provider() {
        let (manager, _temp) = create_test_manager();
        fs::create_dir_all(manager.config_path.parent().unwrap()).unwrap();
        fs::write(
            &manager.config_path,
            "model_provider = \"my-gateway\"\n\n[model_providers.my-gateway]\nname = \"My Gateway\"\n",
        )
        .unwrap();

        let facts = manager.inspect().unwrap();
        assert_eq!(facts.status, DesktopConnectionStatus::Official);
        assert_eq!(facts.external_provider.as_deref(), Some("my-gateway"));
        assert!(!manager.is_taken_over().unwrap());
    }
}
