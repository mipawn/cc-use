//! Reference model metadata from `models.dev` with gzip/ETag caching,
//! provider binding, per-field merging, and catalog filtering.

use crate::{
    db::Database,
    models::Provider,
    shared_runtime::{
        model_mapping::{self, ClientModel},
        provider_presets,
    },
};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

pub const MODELS_DEV_API_URL: &str = "https://models.dev/api.json";
pub const MODELS_DEV_PROVIDER_ALL: &str = "__all__";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
const DEFAULT_QUERY_LIMIT: usize = 200;
const CACHE_FILE_NAME: &str = "models-dev-cache.json";
const PROVIDER_PREF_KEY_PREFIX: &str = "models-dev-provider.";

const OFFICIAL_PROVIDER_PRIORITY: &[&str] = &[
    "anthropic",
    "openai",
    "google",
    "deepseek",
    "xai",
    "mistral",
    "zhipuai",
    "moonshotai",
    "alibaba",
    "minimax",
    "opencode",
    "opencode-go",
    "openrouter",
];

pub const GPT_CONTEXT_WINDOW_CAP: u64 = 272_000;

const ENDPOINT_ALIASES: &[(&str, &str)] = &[
    ("opencode.ai/zen", "opencode.ai/inference/openai"),
    ("opencode.ai/inference", "opencode.ai/inference/openai"),
    ("opencode.ai/zen/go", "opencode.ai/inference/go/openai"),
    (
        "opencode.ai/inference/go",
        "opencode.ai/inference/go/openai",
    ),
];

const BUNDLED_SNAPSHOT_GZ: &[u8] = include_bytes!("../../resources/models-dev-snapshot.json.gz");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelsDevSource {
    Live,
    Cache,
    Bundled,
}

impl ModelsDevSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Cache => "cache",
            Self::Bundled => "bundled",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetadataSources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevModel {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_image: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_reasoning: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_model_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevProvider {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelsDevModel>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevIndex {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default)]
    pub fetched_at: String,
    #[serde(default)]
    pub providers: BTreeMap<String, ModelsDevProvider>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelsDevProviderSummary {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    pub model_count: usize,
}

#[derive(Debug, Clone)]
pub struct ModelsDevFetchResult {
    pub index: Arc<ModelsDevIndex>,
    pub from_cache: bool,
    pub source: ModelsDevSource,
    pub error: Option<String>,
}

struct CachedDiskEntry {
    index: Arc<ModelsDevIndex>,
    mtime: Option<std::time::SystemTime>,
}

static MEMORY_CACHE: OnceLock<RwLock<Option<CachedDiskEntry>>> = OnceLock::new();
static BUNDLED_INDEX: OnceLock<Arc<ModelsDevIndex>> = OnceLock::new();

pub fn bundled_index() -> Arc<ModelsDevIndex> {
    BUNDLED_INDEX
        .get_or_init(|| {
            let decoder = GzDecoder::new(BUNDLED_SNAPSHOT_GZ);
            let mut decoded = Vec::new();
            let parsed = decoder
                .take((MAX_RESPONSE_BYTES + 1) as u64)
                .read_to_end(&mut decoded)
                .ok()
                .filter(|_| decoded.len() <= MAX_RESPONSE_BYTES)
                .and_then(|_| serde_json::from_slice::<ModelsDevIndex>(&decoded).ok())
                .unwrap_or_default();
            Arc::new(parsed)
        })
        .clone()
}

fn memory_cache() -> &'static RwLock<Option<CachedDiskEntry>> {
    MEMORY_CACHE.get_or_init(|| RwLock::new(None))
}

fn cache_file_path() -> Option<PathBuf> {
    crate::db::app_data_dir().map(|dir| dir.join(CACHE_FILE_NAME))
}

fn file_mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn read_memory_cache() -> Option<Arc<ModelsDevIndex>> {
    memory_cache()
        .read()
        .ok()
        .and_then(|guard| guard.as_ref().map(|entry| entry.index.clone()))
}

fn write_memory_cache(index: Arc<ModelsDevIndex>, mtime: Option<std::time::SystemTime>) {
    if let Ok(mut guard) = memory_cache().write() {
        *guard = Some(CachedDiskEntry { index, mtime });
    }
}

fn read_disk_cache(path: &Path) -> Option<(ModelsDevIndex, Option<std::time::SystemTime>)> {
    let mtime = file_mtime(path);
    let raw = std::fs::read(path).ok()?;
    let index = serde_json::from_slice::<ModelsDevIndex>(&raw).ok()?;
    Some((index, mtime))
}

fn write_disk_cache_atomic(
    path: &Path,
    index: &ModelsDevIndex,
) -> Result<Option<std::time::SystemTime>, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create cache dir: {e}"))?;
    }
    let tmp_path = path.with_extension(format!("json.tmp.{}", nanoid::nanoid!(6)));
    let bytes = serde_json::to_vec(index).map_err(|e| format!("Failed to encode cache: {e}"))?;
    std::fs::write(&tmp_path, bytes).map_err(|e| format!("Failed to write cache temp: {e}"))?;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed to persist cache file: {err}"));
    }
    Ok(file_mtime(path))
}

/// Read-only cache lookup for hot paths (local proxy `/v1/models` and Codex sync).
/// Never performs network I/O; checks file mtime so cross-process cache updates take effect.
pub fn cached_index_sync() -> Option<Arc<ModelsDevIndex>> {
    let path = cache_file_path();
    let disk_mtime = path.as_deref().and_then(file_mtime);
    if let Ok(guard) = memory_cache().read() {
        if let Some(entry) = guard.as_ref() {
            if disk_mtime.is_none() || disk_mtime == entry.mtime {
                return Some(entry.index.clone());
            }
        }
    }
    if let Some(path) = path {
        if let Some((disk, mtime)) = read_disk_cache(&path) {
            let arc = Arc::new(disk);
            write_memory_cache(arc.clone(), mtime);
            return Some(arc);
        }
    }
    Some(bundled_index())
}

pub fn provider_preference_key(provider_id: &str) -> String {
    format!("{PROVIDER_PREF_KEY_PREFIX}{provider_id}")
}

pub fn get_provider_preference(db: &Database, provider_id: &str) -> Result<Option<String>, String> {
    let raw = db
        .settings_get_value(&provider_preference_key(provider_id))
        .map_err(|e| e.to_string())?;
    Ok(raw
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty()))
}

pub fn save_provider_preference(
    db: &Database,
    provider_id: &str,
    value: Option<&str>,
) -> Result<Option<String>, String> {
    let key = provider_preference_key(provider_id);
    let cleaned = value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    match cleaned.as_deref() {
        None => {
            db.settings_delete_value(&key).map_err(|e| e.to_string())?;
            Ok(None)
        }
        Some(v) => {
            db.settings_set_value(&key, v).map_err(|e| e.to_string())?;
            Ok(Some(v.to_string()))
        }
    }
}

fn parse_models_dev_image_support(model_obj: &Value) -> Option<bool> {
    let items = model_obj["modalities"]["input"].as_array()?;
    let modalities: Vec<&str> = items
        .iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| !s.is_empty())
        .collect();
    if modalities.is_empty() {
        return None;
    }
    Some(modalities.iter().any(|m| m.eq_ignore_ascii_case("image")))
}

fn parse_models_dev_efforts(model_obj: &Value) -> Option<Vec<String>> {
    let options = model_obj["reasoning_options"].as_array()?;
    for option in options {
        if option["type"].as_str() == Some("effort") {
            if let Some(values) = option["values"].as_array() {
                let collected: Vec<String> = values
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect();
                if let Some(normalized) =
                    model_mapping::normalize_reasoning_efforts(Some(collected))
                {
                    return Some(normalized);
                }
            }
        }
    }
    None
}

/// Parse the raw `https://models.dev/api.json` payload into our compact index.
pub fn parse_raw_api_json(raw: &[u8], etag: Option<String>) -> Result<ModelsDevIndex, String> {
    let root: Value =
        serde_json::from_slice(raw).map_err(|e| format!("Failed to parse models.dev JSON: {e}"))?;
    let obj = root
        .as_object()
        .ok_or_else(|| "models.dev root payload is not a JSON object".to_string())?;

    let mut providers = BTreeMap::new();
    for (provider_key, p_val) in obj {
        let Some(p_obj) = p_val.as_object() else {
            continue;
        };
        let pid = p_obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(provider_key.as_str())
            .to_string();
        let pname = p_obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&pid)
            .to_string();
        let api = p_obj
            .get("api")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let mut models = BTreeMap::new();
        if let Some(raw_models) = p_obj.get("models").and_then(Value::as_object) {
            for (model_key, m_val) in raw_models {
                if !m_val.is_object() {
                    continue;
                }
                let mid = m_val["id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(model_key.as_str())
                    .to_string();
                let mname = m_val["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&mid)
                    .to_string();
                let context_window = m_val["limit"]["context"].as_u64().filter(|n| *n > 0);
                let max_output_tokens = m_val["limit"]["output"].as_u64().filter(|n| *n > 0);
                let supports_image = parse_models_dev_image_support(m_val);
                let reasoning_efforts = parse_models_dev_efforts(m_val);
                let supports_reasoning = m_val["reasoning"]
                    .as_bool()
                    .or_else(|| reasoning_efforts.as_ref().map(|_| true));
                let canonical_model_id = m_val["canonical_model_id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);

                models.insert(
                    mid.clone(),
                    ModelsDevModel {
                        id: mid,
                        name: mname,
                        context_window,
                        max_output_tokens,
                        supports_image,
                        supports_reasoning,
                        reasoning_efforts,
                        canonical_model_id,
                    },
                );
            }
        }

        providers.insert(
            pid.clone(),
            ModelsDevProvider {
                id: pid,
                name: pname,
                api,
                models,
            },
        );
    }

    Ok(ModelsDevIndex {
        etag,
        fetched_at: chrono::Utc::now().to_rfc3339(),
        providers,
    })
}

async fn read_bounded_bytes(response: &mut reqwest::Response) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Failed to read models.dev response: {e}"))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("models.dev response exceeded size limit".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn maybe_gunzip(bytes: Vec<u8>, is_gzip: bool) -> Result<Vec<u8>, String> {
    if !is_gzip && !bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(bytes);
    }
    let decoder = GzDecoder::new(&bytes[..]);
    let mut out = Vec::new();
    let mut limited = decoder.take((MAX_RESPONSE_BYTES + 1) as u64);
    limited
        .read_to_end(&mut out)
        .map_err(|e| format!("Failed to decompress models.dev gzip payload: {e}"))?;
    if out.len() > MAX_RESPONSE_BYTES {
        return Err("models.dev decompressed payload exceeded size limit".to_string());
    }
    Ok(out)
}

pub async fn fetch_index(http_proxy: Option<&str>) -> ModelsDevFetchResult {
    let path = cache_file_path();
    let result = fetch_index_from_url(MODELS_DEV_API_URL, path.as_deref(), http_proxy).await;
    if result.source != ModelsDevSource::Bundled && !result.index.providers.is_empty() {
        let mtime = path.as_deref().and_then(file_mtime);
        write_memory_cache(result.index.clone(), mtime);
    }
    result
}

fn fallback_result(existing: Option<Arc<ModelsDevIndex>>, error: String) -> ModelsDevFetchResult {
    match existing {
        Some(index) => ModelsDevFetchResult {
            index,
            from_cache: true,
            source: ModelsDevSource::Cache,
            error: Some(error),
        },
        None => ModelsDevFetchResult {
            index: bundled_index(),
            from_cache: true,
            source: ModelsDevSource::Bundled,
            error: Some(error),
        },
    }
}

pub(crate) async fn fetch_index_from_url(
    url: &str,
    cache_path: Option<&Path>,
    http_proxy: Option<&str>,
) -> ModelsDevFetchResult {
    let disk_path = cache_path.map(Path::to_path_buf);
    let existing = match read_memory_cache() {
        Some(mem) => Some(mem),
        None => match disk_path.clone() {
            Some(p) => tokio::task::spawn_blocking(move || read_disk_cache(&p))
                .await
                .ok()
                .flatten()
                .map(|(idx, _)| Arc::new(idx)),
            None => None,
        },
    };

    let client = match crate::services::http_client::outbound_client_builder_for_proxy(http_proxy)
        .and_then(|b| {
            b.timeout(REQUEST_TIMEOUT)
                .build()
                .map_err(|e| format!("Failed to build HTTP client: {e}"))
        }) {
        Ok(c) => c,
        Err(err) => {
            log::warn!("models.dev HTTP client init failed: {err}");
            return fallback_result(existing, err);
        }
    };

    let mut req = client.get(url).header("Accept-Encoding", "gzip").header(
        "User-Agent",
        crate::services::model_catalog::DEFAULT_MODEL_LIST_USER_AGENT,
    );
    if let Some(etag) = existing.as_ref().and_then(|c| c.etag.as_deref()) {
        req = req.header("If-None-Match", etag);
    }

    let mut response = match req.send().await {
        Ok(resp) => resp,
        Err(err) => {
            let msg = format!("Failed to fetch models.dev: {err}");
            log::warn!("{msg}");
            return fallback_result(existing, msg);
        }
    };

    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        if let Some(cached) = existing {
            return ModelsDevFetchResult {
                index: cached,
                from_cache: true,
                source: ModelsDevSource::Cache,
                error: None,
            };
        }
    }

    if !response.status().is_success() {
        let msg = format!("models.dev returned HTTP {}", response.status());
        log::warn!("{msg}");
        return fallback_result(existing, msg);
    }

    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let is_gzip = response
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|enc| enc.to_ascii_lowercase().contains("gzip"));

    let raw_bytes = match read_bounded_bytes(&mut response).await {
        Ok(b) => b,
        Err(err) => {
            log::warn!("{err}");
            return fallback_result(existing, err);
        }
    };

    let parse_result = tokio::task::spawn_blocking(move || -> Result<ModelsDevIndex, String> {
        let decoded = maybe_gunzip(raw_bytes, is_gzip)?;
        let parsed = parse_raw_api_json(&decoded, etag)?;
        if let Some(path) = disk_path.as_deref() {
            if let Err(err) = write_disk_cache_atomic(path, &parsed) {
                log::warn!("models.dev disk cache write skipped: {err}");
            }
        }
        Ok(parsed)
    })
    .await
    .map_err(|e| format!("models.dev parse task panicked: {e}"))
    .and_then(|res| res);

    match parse_result {
        Ok(parsed) => {
            let arc = Arc::new(parsed);
            ModelsDevFetchResult {
                index: arc,
                from_cache: false,
                source: ModelsDevSource::Live,
                error: None,
            }
        }
        Err(err) => {
            log::warn!("{err}");
            fallback_result(existing, err)
        }
    }
}

fn normalize_name(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn is_version_segment(segment: &str) -> bool {
    let Some(rest) = segment.strip_prefix('v') else {
        return false;
    };
    let digits_end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_end == 0 {
        return false;
    }
    let tail = &rest[digits_end..];
    if tail.is_empty() {
        return true;
    }
    if let Some(sub) = tail
        .strip_prefix("alpha")
        .or_else(|| tail.strip_prefix("beta"))
    {
        return sub.is_empty() || sub.chars().all(|c| c.is_ascii_digit());
    }
    false
}

/// Normalize an API URL into `host(/segment)*` after stripping trailing version
/// and standard endpoint segments (`chat/completions`, `responses`, `messages`),
/// then resolve known endpoint aliases (e.g. OpenCode `/zen` -> `/inference/openai`).
pub fn endpoint_key(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = url::Url::parse(&candidate).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let mut segments: Vec<String> = parsed
        .path()
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    loop {
        let len = segments.len();
        if len >= 2 && segments[len - 1] == "completions" && segments[len - 2] == "chat" {
            segments.truncate(len - 2);
        } else if len >= 1
            && (matches!(segments[len - 1].as_str(), "responses" | "messages")
                || is_version_segment(&segments[len - 1]))
        {
            segments.pop();
        } else {
            break;
        }
    }
    let key = if segments.is_empty() {
        host
    } else {
        format!("{host}/{}", segments.join("/"))
    };
    for &(alias, canonical) in ENDPOINT_ALIASES {
        if key == alias {
            return Some(canonical.to_string());
        }
    }
    Some(key)
}

/// Compute the auto-recommended `models.dev` provider ID ignoring manual overrides.
pub fn auto_recommended_provider_id(index: &ModelsDevIndex, provider: &Provider) -> Option<String> {
    if let Some(preset_pid) =
        provider_presets::models_dev_provider_id_for_preset(&provider.preset_id)
    {
        if index.providers.contains_key(preset_pid) {
            return Some(preset_pid.to_string());
        }
    }

    if let Some(target_key) = endpoint_key(&provider.base_url) {
        if let Some((pid, _)) = index.providers.iter().find(|(_, entry)| {
            entry
                .api
                .as_deref()
                .and_then(endpoint_key)
                .is_some_and(|api_key| api_key == target_key)
        }) {
            return Some(pid.clone());
        }
    }

    let norm_provider_name = normalize_name(&provider.name);
    if !norm_provider_name.is_empty() {
        for (pid, entry) in &index.providers {
            if normalize_name(pid) == norm_provider_name
                || normalize_name(&entry.name) == norm_provider_name
            {
                return Some(pid.clone());
            }
        }
    }

    None
}

/// Resolve the active `models.dev` provider ID considering an explicit/saved override.
/// Returns `None` when global matching is requested (`__all__`) or no provider matched.
pub fn resolve_provider_id(
    index: &ModelsDevIndex,
    provider: &Provider,
    override_or_saved: Option<&str>,
) -> Option<String> {
    if let Some(raw) = override_or_saved.map(str::trim).filter(|s| !s.is_empty()) {
        if raw == MODELS_DEV_PROVIDER_ALL {
            return None;
        }
        if index.providers.contains_key(raw) {
            return Some(raw.to_string());
        }
    }
    auto_recommended_provider_id(index, provider)
}

fn strip_date_suffix(id: &str) -> Option<&str> {
    // Handles `-YYYYMMDD`, `@YYYYMMDD`, `-YYYY-MM-DD` (UTF-8 char-boundary safe)
    if let Some((head, tail)) = id.rsplit_once('@') {
        if !head.is_empty() && tail.len() == 8 && tail.chars().all(|c| c.is_ascii_digit()) {
            return Some(head);
        }
    }
    if id.len() > 11 {
        let split_at = id.len() - 11;
        if id.is_char_boundary(split_at) {
            let (head, tail) = id.split_at(split_at);
            if let Some(date_part) = tail.strip_prefix('-') {
                let parts: Vec<&str> = date_part.split('-').collect();
                if parts.len() == 3
                    && parts[0].len() == 4
                    && parts[1].len() == 2
                    && parts[2].len() == 2
                    && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
                    && !head.is_empty()
                {
                    return Some(head);
                }
            }
        }
    }
    if id.len() > 9 {
        let split_at = id.len() - 9;
        if id.is_char_boundary(split_at) {
            let (head, tail) = id.split_at(split_at);
            if let Some(date_part) = tail.strip_prefix('-') {
                if date_part.len() == 8
                    && date_part.chars().all(|c| c.is_ascii_digit())
                    && !head.is_empty()
                {
                    return Some(head);
                }
            }
        }
    }
    None
}

fn push_unique(candidates: &mut Vec<String>, seen: &mut HashSet<String>, value: &str) {
    let s = value.trim();
    if !s.is_empty() && seen.insert(s.to_string()) {
        candidates.push(s.to_string());
    }
}

fn strip_1m_suffix(id: &str) -> Option<&str> {
    if id.len() > 4 && id[id.len() - 4..].eq_ignore_ascii_case("[1m]") {
        let head = id[..id.len() - 4].trim();
        if !head.is_empty() {
            return Some(head);
        }
    }
    None
}

fn replace_between_digits(input: &str, from: char, to: char) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    for (idx, ch) in input.char_indices() {
        if ch == from
            && idx > 0
            && idx + 1 < bytes.len()
            && bytes[idx - 1].is_ascii_digit()
            && bytes[idx + 1].is_ascii_digit()
        {
            out.push(to);
        } else {
            out.push(ch);
        }
    }
    out
}

fn candidate_model_ids(raw_id: &str) -> Vec<String> {
    let trimmed = raw_id.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();

    push_unique(&mut candidates, &mut seen, trimmed);
    push_unique(&mut candidates, &mut seen, &trimmed.to_ascii_lowercase());

    if let Some((_, rest)) = trimmed.split_once('/') {
        push_unique(&mut candidates, &mut seen, rest);
        push_unique(&mut candidates, &mut seen, &rest.to_ascii_lowercase());
    }

    let snapshot_len = candidates.len();
    for i in 0..snapshot_len {
        let base = candidates[i].clone();
        if let Some((before_colon, _)) = base.split_once(':') {
            push_unique(&mut candidates, &mut seen, before_colon);
        }
    }

    let snapshot_len = candidates.len();
    for i in 0..snapshot_len {
        let base = candidates[i].clone();
        if let Some(stripped) = strip_1m_suffix(&base) {
            push_unique(&mut candidates, &mut seen, stripped);
        }
    }

    let snapshot_len = candidates.len();
    for i in 0..snapshot_len {
        let base = candidates[i].clone();
        if let Some(stripped) = strip_date_suffix(&base) {
            push_unique(&mut candidates, &mut seen, stripped);
        }
    }

    let snapshot_len = candidates.len();
    for i in 0..snapshot_len {
        let base = candidates[i].clone();
        if base.contains('@') {
            push_unique(&mut candidates, &mut seen, &base.replace('@', "-"));
        }
    }

    let snapshot_len = candidates.len();
    for i in 0..snapshot_len {
        let base = candidates[i].clone();
        let dashed = replace_between_digits(&base, '.', '-');
        let dotted = replace_between_digits(&base, '-', '.');
        push_unique(&mut candidates, &mut seen, &dashed);
        push_unique(&mut candidates, &mut seen, &dotted);
    }

    candidates
}

pub fn is_gpt_model_id(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    let tail = lower.rsplit('/').next().unwrap_or(&lower);
    tail.starts_with("gpt-") || lower.contains("/gpt-") || lower.contains("-gpt-")
}

#[derive(Debug, Clone, Copy)]
pub struct ModelsDevLookup<'a> {
    pub model: &'a ModelsDevModel,
    pub provider_id: &'a str,
    pub from_exact_provider: bool,
}

fn find_in_provider<'a>(
    provider: &'a ModelsDevProvider,
    candidates: &[String],
) -> Option<&'a ModelsDevModel> {
    for candidate in candidates {
        if let Some(exact) = provider.models.get(candidate) {
            return Some(exact);
        }
    }
    for candidate in candidates {
        if let Some((_, model)) = provider
            .models
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(candidate))
        {
            return Some(model);
        }
    }
    None
}

fn completeness_score(model: &ModelsDevModel) -> usize {
    usize::from(model.context_window.is_some())
        + usize::from(model.max_output_tokens.is_some())
        + usize::from(model.supports_image.is_some())
        + usize::from(model.supports_reasoning.is_some())
        + usize::from(model.reasoning_efforts.is_some())
}

pub fn lookup_model_with_context<'a>(
    index: &'a ModelsDevIndex,
    preferred_provider_id: Option<&str>,
    raw_model_id: &str,
) -> Option<ModelsDevLookup<'a>> {
    if index.providers.is_empty() {
        return None;
    }
    let candidates = candidate_model_ids(raw_model_id);
    if candidates.is_empty() {
        return None;
    }

    if let Some(pid) = preferred_provider_id.filter(|s| !s.is_empty()) {
        if let Some(provider) = index.providers.get(pid) {
            if let Some(found) = find_in_provider(provider, &candidates) {
                return Some(ModelsDevLookup {
                    model: found,
                    provider_id: provider.id.as_str(),
                    from_exact_provider: true,
                });
            }
        }
    }

    if let Some((prefix, _)) = raw_model_id.trim().split_once('/') {
        let prefix_lower = prefix.to_ascii_lowercase();
        if let Some(provider) = index
            .providers
            .get(prefix)
            .or_else(|| index.providers.get(&prefix_lower))
        {
            if let Some(found) = find_in_provider(provider, &candidates) {
                return Some(ModelsDevLookup {
                    model: found,
                    provider_id: provider.id.as_str(),
                    from_exact_provider: true,
                });
            }
        }
    }

    // Canonical vendor fallback: follow canonical_model_id links first, and only
    // resolve if all valid canonical targets agree on a single vendor entry.
    let mut canonical_targets: BTreeMap<String, (&'a str, &'a ModelsDevModel)> = BTreeMap::new();
    for provider in index.providers.values() {
        if let Some(found) = find_in_provider(provider, &candidates) {
            if let Some(canonical) = found.canonical_model_id.as_deref() {
                if let Some((vendor_id, vendor_model_id)) = canonical.split_once('/') {
                    if let Some(vendor_provider) = index.providers.get(vendor_id) {
                        if let Some(vendor_model) = vendor_provider.models.get(vendor_model_id) {
                            canonical_targets.insert(
                                canonical.to_string(),
                                (vendor_provider.id.as_str(), vendor_model),
                            );
                        }
                    }
                }
            }
        }
    }
    if canonical_targets.len() == 1 {
        let (vendor_pid, vendor_model) = canonical_targets.into_values().next()?;
        return Some(ModelsDevLookup {
            model: vendor_model,
            provider_id: vendor_pid,
            from_exact_provider: false,
        });
    }

    for &pid in OFFICIAL_PROVIDER_PRIORITY {
        if let Some(provider) = index.providers.get(pid) {
            if let Some(found) = find_in_provider(provider, &candidates) {
                if found.canonical_model_id.is_none() {
                    return Some(ModelsDevLookup {
                        model: found,
                        provider_id: provider.id.as_str(),
                        from_exact_provider: false,
                    });
                }
            }
        }
    }

    let mut best: Option<(usize, &'a str, &'a ModelsDevModel)> = None;
    for provider in index.providers.values() {
        if let Some(found) = find_in_provider(provider, &candidates) {
            if found.canonical_model_id.is_some() {
                continue;
            }
            let score = completeness_score(found);
            if best.is_none_or(|(best_score, _, _)| score > best_score) {
                best = Some((score, provider.id.as_str(), found));
            }
        }
    }
    best.map(|(_, pid, model)| ModelsDevLookup {
        model,
        provider_id: pid,
        from_exact_provider: false,
    })
}

pub fn lookup_model<'a>(
    index: &'a ModelsDevIndex,
    preferred_provider_id: Option<&str>,
    raw_model_id: &str,
) -> Option<&'a ModelsDevModel> {
    lookup_model_with_context(index, preferred_provider_id, raw_model_id).map(|hit| hit.model)
}

/// Merge a supplier `ClientModel` with a resolved `ModelsDevLookup`, returning
/// both the merged model and per-field provenance (`"upstream"` or `"models_dev"`).
/// Supplier-provided fields always take precedence; `models.dev` only fills gaps.
pub fn merge_client_model_with_sources(
    supplier: ClientModel,
    lookup: Option<ModelsDevLookup<'_>>,
) -> (ClientModel, ModelMetadataSources) {
    let mut sources = ModelMetadataSources {
        context_window: supplier
            .context_window
            .filter(|v| *v > 0)
            .map(|_| "upstream".to_string()),
        max_output_tokens: supplier
            .max_output_tokens
            .filter(|v| *v > 0)
            .map(|_| "upstream".to_string()),
        supports_image: supplier.supports_image.map(|_| "upstream".to_string()),
        supports_reasoning: supplier.supports_reasoning.map(|_| "upstream".to_string()),
        reasoning_efforts: if supplier.supports_reasoning == Some(false) {
            None
        } else {
            model_mapping::normalize_reasoning_efforts(supplier.reasoning_efforts.clone())
                .map(|_| "upstream".to_string())
        },
    };

    let Some(hit) = lookup else {
        return (supplier, sources);
    };
    let ref_model = hit.model;

    let display_name = {
        let trimmed = supplier.display_name.trim();
        if !trimmed.is_empty() && trimmed != supplier.id.trim() {
            trimmed.to_string()
        } else if !ref_model.name.trim().is_empty() {
            ref_model.name.trim().to_string()
        } else {
            supplier.id.clone()
        }
    };

    let context_window = if let Some(ctx) = supplier.context_window.filter(|v| *v > 0) {
        Some(ctx)
    } else if let Some(ctx) = ref_model.context_window {
        sources.context_window = Some("models_dev".to_string());
        if !hit.from_exact_provider && is_gpt_model_id(&supplier.id) {
            Some(ctx.min(GPT_CONTEXT_WINDOW_CAP))
        } else {
            Some(ctx)
        }
    } else {
        None
    };

    let max_output_tokens = if let Some(out) = supplier.max_output_tokens.filter(|v| *v > 0) {
        Some(out)
    } else if let Some(out) = ref_model.max_output_tokens {
        sources.max_output_tokens = Some("models_dev".to_string());
        Some(out)
    } else {
        None
    };

    let supports_image = if let Some(img) = supplier.supports_image {
        Some(img)
    } else if let Some(img) = ref_model.supports_image {
        sources.supports_image = Some("models_dev".to_string());
        Some(img)
    } else {
        None
    };

    let reasoning_efforts = if supplier.supports_reasoning == Some(false) {
        None
    } else if let Some(sup_efforts) =
        model_mapping::normalize_reasoning_efforts(supplier.reasoning_efforts)
    {
        Some(sup_efforts)
    } else if let Some(ref_efforts) =
        model_mapping::normalize_reasoning_efforts(ref_model.reasoning_efforts.clone())
    {
        sources.reasoning_efforts = Some("models_dev".to_string());
        Some(ref_efforts)
    } else {
        None
    };

    let supports_reasoning = if let Some(sr) = supplier.supports_reasoning {
        Some(sr)
    } else if let Some(sr) = ref_model.supports_reasoning {
        sources.supports_reasoning = Some("models_dev".to_string());
        Some(sr)
    } else if reasoning_efforts.is_some() {
        sources.supports_reasoning = sources.reasoning_efforts.clone();
        Some(true)
    } else {
        None
    };

    let merged = ClientModel {
        id: supplier.id,
        display_name,
        context_window,
        max_output_tokens,
        supports_image,
        supports_reasoning,
        reasoning_efforts,
        api: supplier.api,
    };
    (merged, sources)
}

/// Merge a supplier `ClientModel` with a reference `ModelsDevModel`.
/// Supplier-provided fields always take precedence; `models.dev` only fills gaps.
pub fn merge_client_model(
    supplier: ClientModel,
    reference: Option<&ModelsDevModel>,
) -> ClientModel {
    let lookup = reference.map(|model| ModelsDevLookup {
        model,
        provider_id: "",
        from_exact_provider: true,
    });
    merge_client_model_with_sources(supplier, lookup).0
}

pub fn enrich_client_models_with_sources(
    models: Vec<ClientModel>,
    index: &ModelsDevIndex,
    preferred_provider_id: Option<&str>,
) -> (Vec<ClientModel>, BTreeMap<String, ModelMetadataSources>) {
    if index.providers.is_empty() {
        let mut sources = BTreeMap::new();
        for model in &models {
            let (_, s) = merge_client_model_with_sources(model.clone(), None);
            sources.insert(model.id.clone(), s);
        }
        return (models, sources);
    }
    let mut out_models = Vec::with_capacity(models.len());
    let mut out_sources = BTreeMap::new();
    for model in models {
        let lookup = lookup_model_with_context(index, preferred_provider_id, &model.id);
        let (merged, src) = merge_client_model_with_sources(model, lookup);
        out_sources.insert(merged.id.clone(), src);
        out_models.push(merged);
    }
    (out_models, out_sources)
}

pub fn enrich_client_models(
    models: Vec<ClientModel>,
    index: &ModelsDevIndex,
    preferred_provider_id: Option<&str>,
) -> Vec<ClientModel> {
    enrich_client_models_with_sources(models, index, preferred_provider_id).0
}

pub fn provider_summaries(index: &ModelsDevIndex) -> Vec<ModelsDevProviderSummary> {
    index
        .providers
        .values()
        .map(|provider| ModelsDevProviderSummary {
            id: provider.id.clone(),
            name: provider.name.clone(),
            api: provider.api.clone(),
            model_count: provider.models.len(),
        })
        .collect()
}

fn to_client_model(model: &ModelsDevModel) -> ClientModel {
    ClientModel {
        id: model.id.clone(),
        display_name: if model.name.trim().is_empty() {
            model.id.clone()
        } else {
            model.name.clone()
        },
        context_window: model.context_window,
        max_output_tokens: model.max_output_tokens,
        supports_image: model.supports_image,
        supports_reasoning: model
            .supports_reasoning
            .or_else(|| model.reasoning_efforts.as_ref().map(|_| true)),
        reasoning_efforts: model.reasoning_efforts.clone(),
        api: None,
    }
}

/// Filter models in `models.dev` by provider (or deduplicated global view when `None`),
/// search text, image capability, reasoning capability, and minimum context window.
pub fn query_models(
    index: &ModelsDevIndex,
    active_provider_id: Option<&str>,
    search: Option<&str>,
    supports_image: Option<bool>,
    supports_reasoning: Option<bool>,
    min_context_window: Option<u64>,
    limit: Option<usize>,
) -> (Vec<ClientModel>, usize) {
    let mut collected: BTreeMap<String, ClientModel> = BTreeMap::new();

    if let Some(pid) = active_provider_id.filter(|s| !s.is_empty() && *s != MODELS_DEV_PROVIDER_ALL)
    {
        if let Some(provider) = index.providers.get(pid) {
            for model in provider.models.values() {
                collected.insert(model.id.clone(), to_client_model(model));
            }
        }
    } else {
        for &pid in OFFICIAL_PROVIDER_PRIORITY {
            if let Some(provider) = index.providers.get(pid) {
                for model in provider.models.values() {
                    collected
                        .entry(model.id.clone())
                        .or_insert_with(|| to_client_model(model));
                }
            }
        }
        for provider in index.providers.values() {
            for model in provider.models.values() {
                collected
                    .entry(model.id.clone())
                    .or_insert_with(|| to_client_model(model));
            }
        }
    }

    let needle = search
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    let filtered: Vec<ClientModel> = collected
        .into_values()
        .filter(|model| {
            if let Some(ref q) = needle {
                let hay = format!("{} {}", model.id, model.display_name).to_ascii_lowercase();
                if !hay.contains(q) {
                    return false;
                }
            }
            if supports_image == Some(true) && model.supports_image != Some(true) {
                return false;
            }
            if supports_reasoning == Some(true)
                && model.supports_reasoning != Some(true)
                && model.reasoning_efforts.is_none()
            {
                return false;
            }
            if let Some(min_ctx) = min_context_window.filter(|v| *v > 0) {
                if !model.context_window.is_some_and(|ctx| ctx >= min_ctx) {
                    return false;
                }
            }
            true
        })
        .collect();

    let total = filtered.len();
    let max_items = limit.unwrap_or(DEFAULT_QUERY_LIMIT).min(1000);
    let limited = filtered.into_iter().take(max_items).collect();
    (limited, total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_runtime::model_mapping::ONE_M_CONTEXT_THRESHOLD;
    use flate2::{write::GzEncoder, Compression};
    use serde_json::json;
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn dummy_provider(name: &str, base_url: &str, preset_id: &str) -> Provider {
        Provider {
            query_config: None,
            request_headers: None,
            wallet_balance_script: None,
            id: "prov-1".into(),
            name: name.into(),
            base_url: base_url.into(),
            http_proxy: None,
            website: None,
            remark: None,
            token: None,
            icon: None,
            wallet_balance_type: "none".into(),
            wallet_balance_url: None,
            wallet_balance_path: None,
            wallet_balance_headers: None,
            wallet_balance_user_id: None,
            cached_wallet_balance: None,
            cached_wallet_balance_currency: None,
            last_balance_checked_at: None,
            usage_type: "none".into(),
            usage_url: None,
            usage_path: None,
            usage_headers: None,
            cached_usage: None,
            last_usage_checked_at: None,
            is_active: true,
            sort_order: 0,
            preset_id: preset_id.into(),
            query_scope: "account".into(),
            default_key_config: None,
            request_adapter: "none".into(),
            responses_rectifier: true,
        }
    }

    fn sample_api_json() -> Value {
        json!({
            "anthropic": {
                "id": "anthropic",
                "name": "Anthropic",
                "models": {
                    "claude-opus-4-6": {
                        "id": "claude-opus-4-6",
                        "name": "Claude Opus 4.6",
                        "attachment": true,
                        "reasoning": true,
                        "reasoning_options": [
                            { "type": "toggle" },
                            { "type": "effort", "values": ["low", "medium", "high", "max"] }
                        ],
                        "modalities": { "input": ["text", "image", "pdf"], "output": ["text"] },
                        "limit": { "context": 1000000, "output": 128000 }
                    }
                }
            },
            "aimlapi": {
                "id": "aimlapi",
                "name": "AI/ML API",
                "api": "https://api.aimlapi.com/v1",
                "models": {
                    "mistralai/mistral-large": {
                        "id": "mistralai/mistral-large",
                        "name": "Mistral Large",
                        "attachment": true,
                        "reasoning": false,
                        "modalities": { "input": ["text", "pdf"], "output": ["text"] },
                        "limit": { "context": 128000, "output": 8192 }
                    }
                }
            },
            "deepseek": {
                "id": "deepseek",
                "name": "DeepSeek",
                "api": "https://api.deepseek.com",
                "models": {
                    "deepseek-v4-pro": {
                        "id": "deepseek-v4-pro",
                        "name": "DeepSeek V4 Pro",
                        "attachment": false,
                        "reasoning": true,
                        "reasoning_options": [
                            { "type": "effort", "values": ["low", "high", "max"] }
                        ],
                        "modalities": { "input": ["text"], "output": ["text"] },
                        "limit": { "context": 1048576, "output": 393216 }
                    }
                }
            },
            "opencode": {
                "id": "opencode",
                "name": "OpenCode",
                "api": "https://opencode.ai/inference/openai/v1",
                "models": {}
            },
            "opencode-go": {
                "id": "opencode-go",
                "name": "OpenCode Go",
                "api": "https://opencode.ai/inference/go/openai/v1",
                "models": {
                    "glm-5": {
                        "id": "glm-5",
                        "name": "GLM-5 (Go)",
                        "modalities": { "input": ["text"], "output": ["text"] },
                        "limit": { "context": 200000, "output": 16384 }
                    }
                }
            },
            "commandcode": {
                "id": "commandcode",
                "name": "CommandCode",
                "api": "https://api.commandcode.ai/provider/v1",
                "models": {}
            }
        })
    }

    #[test]
    fn parses_modalities_strictly_without_misreading_attachment() {
        let raw = serde_json::to_vec(&sample_api_json()).unwrap();
        let index = parse_raw_api_json(&raw, Some("\"etag-1\"".into())).unwrap();

        let opus = &index.providers["anthropic"].models["claude-opus-4-6"];
        assert_eq!(opus.supports_image, Some(true));
        assert_eq!(opus.supports_reasoning, Some(true));
        assert_eq!(
            opus.reasoning_efforts,
            Some(vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "max".into()
            ])
        );
        assert_eq!(opus.context_window, Some(1_000_000));
        assert_eq!(opus.max_output_tokens, Some(128_000));

        // attachment=true with ["text", "pdf"] MUST NOT be marked as supporting image
        let mistral = &index.providers["aimlapi"].models["mistralai/mistral-large"];
        assert_eq!(mistral.supports_image, Some(false));
        assert_eq!(mistral.supports_reasoning, Some(false));
    }

    #[test]
    fn resolves_builtin_presets_base_urls_names_and_explicit_overrides() {
        let raw = serde_json::to_vec(&sample_api_json()).unwrap();
        let index = parse_raw_api_json(&raw, None).unwrap();

        let ds = dummy_provider("My DS", "https://custom.relay.example", "deepseek");
        assert_eq!(
            resolve_provider_id(&index, &ds, None).as_deref(),
            Some("deepseek")
        );

        let go = dummy_provider("Go", "https://custom.example", "opencode-go");
        assert_eq!(
            resolve_provider_id(&index, &go, None).as_deref(),
            Some("opencode-go")
        );

        let cc = dummy_provider("CC", "https://custom.example", "command-code");
        assert_eq!(
            resolve_provider_id(&index, &cc, None).as_deref(),
            Some("commandcode")
        );

        let custom_url =
            dummy_provider("Station A", "https://opencode.ai/inference/go/v1", "custom");
        assert_eq!(
            resolve_provider_id(&index, &custom_url, None).as_deref(),
            Some("opencode-go")
        );

        let exact_name = dummy_provider("DeepSeek", "https://proxy.example.com", "newapi");
        assert_eq!(
            resolve_provider_id(&index, &exact_name, None).as_deref(),
            Some("deepseek")
        );

        let generic_relay = dummy_provider("DeepSeek Proxy", "https://proxy.example.com", "newapi");
        assert_eq!(resolve_provider_id(&index, &generic_relay, None), None);

        let zen_alias = dummy_provider("OpenCode Zen", "https://opencode.ai/zen/v1", "custom");
        assert_eq!(
            resolve_provider_id(&index, &zen_alias, None).as_deref(),
            Some("opencode")
        );

        assert_eq!(
            resolve_provider_id(&index, &ds, Some(MODELS_DEV_PROVIDER_ALL)),
            None
        );
        assert_eq!(
            resolve_provider_id(&index, &generic_relay, Some("anthropic")).as_deref(),
            Some("anthropic")
        );
    }

    #[test]
    fn bundled_snapshot_decodes_and_contains_core_providers() {
        let bundled = bundled_index();
        assert!(bundled.providers.contains_key("anthropic"));
        assert!(bundled.providers.contains_key("openai"));
    }

    #[test]
    fn dot_dash_normalization_canonical_fallback_and_gpt_cap_work() {
        let raw = serde_json::to_vec(&json!({
            "anthropic": {
                "id": "anthropic",
                "name": "Anthropic",
                "models": {
                    "claude-sonnet-4-6": {
                        "id": "claude-sonnet-4-6",
                        "name": "Claude Sonnet 4.6",
                        "limit": { "context": 1000000, "output": 64000 }
                    }
                }
            },
            "openai": {
                "id": "openai",
                "name": "OpenAI",
                "models": {
                    "gpt-5": {
                        "id": "gpt-5",
                        "name": "GPT-5",
                        "limit": { "context": 400000, "output": 128000 }
                    }
                }
            },
            "reseller": {
                "id": "reseller",
                "name": "Reseller",
                "api": "https://reseller.example.com/v1",
                "models": {
                    "claude-sonnet-4.6": {
                        "id": "claude-sonnet-4.6",
                        "name": "Sonnet Reseller",
                        "canonical_model_id": "anthropic/claude-sonnet-4-6"
                    }
                }
            }
        }))
        .unwrap();
        let index = parse_raw_api_json(&raw, None).unwrap();

        let (enriched, sources) = enrich_client_models_with_sources(
            vec![
                ClientModel {
                    id: "claude-sonnet-4.6".into(),
                    display_name: "claude-sonnet-4.6".into(),
                    ..Default::default()
                },
                ClientModel {
                    id: "gpt-5".into(),
                    display_name: "gpt-5".into(),
                    ..Default::default()
                },
            ],
            &index,
            None,
        );
        assert_eq!(enriched[0].context_window, Some(1_000_000));
        assert_eq!(
            sources["claude-sonnet-4.6"].context_window.as_deref(),
            Some("models_dev")
        );
        // Generic vendor fallback caps GPT context window at 272k
        assert_eq!(enriched[1].context_window, Some(GPT_CONTEXT_WINDOW_CAP));
    }

    #[test]
    fn merges_with_supplier_priority_and_matches_prefixes_and_dates() {
        let raw = serde_json::to_vec(&sample_api_json()).unwrap();
        let index = parse_raw_api_json(&raw, None).unwrap();

        let supplier_models = vec![
            ClientModel {
                id: "anthropic/claude-opus-4-6:free".into(),
                display_name: "anthropic/claude-opus-4-6:free".into(),
                context_window: Some(256_000),
                max_output_tokens: None,
                // Supplier explicitly says no image; models.dev must NOT override this.
                supports_image: Some(false),
                supports_reasoning: None,
                reasoning_efforts: None,
                api: None,
            },
            ClientModel {
                id: "deepseek-v4-pro-20261101".into(),
                display_name: "Custom Pro".into(),
                context_window: None,
                max_output_tokens: None,
                supports_image: None,
                supports_reasoning: None,
                reasoning_efforts: None,
                api: None,
            },
        ];

        let enriched = enrich_client_models(supplier_models, &index, None);
        assert_eq!(enriched[0].display_name, "Claude Opus 4.6");
        assert_eq!(enriched[0].context_window, Some(256_000));
        assert_eq!(enriched[0].max_output_tokens, Some(128_000));
        assert_eq!(enriched[0].supports_image, Some(false));
        assert_eq!(enriched[0].supports_reasoning, Some(true));
        assert_eq!(
            enriched[0].reasoning_efforts,
            Some(vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "max".into()
            ])
        );

        assert_eq!(enriched[1].display_name, "Custom Pro");
        assert_eq!(enriched[1].context_window, Some(1_048_576));
        assert_eq!(enriched[1].supports_image, Some(false));
        assert_eq!(
            enriched[1].reasoning_efforts,
            Some(vec!["low".into(), "high".into(), "max".into()])
        );

        // Supplier explicitly disabling reasoning suppresses reference reasoning_efforts,
        // and multi-byte UTF-8 model IDs never panic in strip_date_suffix.
        let disabled_and_utf8 = enrich_client_models(
            vec![
                ClientModel {
                    id: "deepseek-v4-pro".into(),
                    display_name: "No Think Pro".into(),
                    supports_reasoning: Some(false),
                    ..Default::default()
                },
                ClientModel {
                    id: "模型测试-2026".into(),
                    display_name: "UTF8 Model".into(),
                    ..Default::default()
                },
            ],
            &index,
            None,
        );
        assert_eq!(disabled_and_utf8[0].supports_reasoning, Some(false));
        assert_eq!(disabled_and_utf8[0].reasoning_efforts, None);
        assert_eq!(disabled_and_utf8[1].id, "模型测试-2026");
    }

    #[test]
    fn query_models_filters_by_provider_search_and_capabilities() {
        let raw = serde_json::to_vec(&sample_api_json()).unwrap();
        let index = parse_raw_api_json(&raw, None).unwrap();

        let (vision_only, total) = query_models(&index, None, None, Some(true), None, None, None);
        assert_eq!(total, 1);
        assert_eq!(vision_only[0].id, "claude-opus-4-6");

        let (one_m_reasoning, total2) = query_models(
            &index,
            Some("deepseek"),
            Some("pro"),
            None,
            Some(true),
            Some(ONE_M_CONTEXT_THRESHOLD),
            None,
        );
        assert_eq!(total2, 1);
        assert_eq!(one_m_reasoning[0].id, "deepseek-v4-pro");
    }

    #[tokio::test]
    async fn fetch_supports_gzip_etag_304_and_stale_cache_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("models-dev-cache.json");

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&serde_json::to_vec(&sample_api_json()).unwrap())
            .unwrap();
        let gz_bytes = gz.finish().unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Request 1: 200 gzip + ETag
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await.unwrap();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                gz_bytes.len()
            );
            sock.write_all(header.as_bytes()).await.unwrap();
            sock.write_all(&gz_bytes).await.unwrap();
            drop(sock);

            // Request 2: Expect If-None-Match: "v1" -> return 304
            let (mut sock, _) = listener.accept().await.unwrap();
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req_text.contains("if-none-match: \"v1\"")
                    || req_text.contains("If-None-Match: \"v1\""),
                "Expected If-None-Match header, got:\n{req_text}"
            );
            sock.write_all(b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            drop(sock);

            // Request 3: Upstream error -> fallback to stale disk cache
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
        });

        let url = format!("http://{addr}/api.json");

        let r1 = fetch_index_from_url(&url, Some(&cache_path), None).await;
        assert!(!r1.from_cache);
        assert!(r1.error.is_none());
        assert_eq!(r1.index.etag.as_deref(), Some("\"v1\""));
        assert!(r1.index.providers.contains_key("anthropic"));
        assert!(cache_path.exists());

        let r2 = fetch_index_from_url(&url, Some(&cache_path), None).await;
        assert!(r2.from_cache);
        assert!(r2.error.is_none());
        assert!(r2.index.providers.contains_key("deepseek"));

        let r3 = fetch_index_from_url(&url, Some(&cache_path), None).await;
        assert!(r3.from_cache);
        assert!(r3.error.is_some());
        assert!(r3.index.providers.contains_key("anthropic"));

        server.await.unwrap();
    }
}
