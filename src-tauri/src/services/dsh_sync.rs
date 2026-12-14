//! Direct configuration sync for DeepSeek Harness (DSH).
//!
//! Writes `cc-use-*` multi-protocol provider routes into `~/.dsh/profiles/*/cordis.patch.yml`
//! under the built-in `llm-pi-ai` (`@deepseek-ai/dsh-llm-pi-ai`) plugin and stores
//! gateway session tokens under `CC_USE_GW_*` keys in `~/.dsh/.credentials.yaml`.
//! Never reads or exposes existing credentials to the UI, and never mutates
//! non-`cc-use-` entries.

use crate::db::Database;
use crate::models::Gateway;
use crate::shared_runtime::{gateway_model_policy, model_mapping::ClientModel};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Sequence, Value as YamlValue};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const MANAGED_ROUTE_PREFIX: &str = "cc-use-";
pub const CREDENTIAL_REF_PREFIX: &str = "CC_USE_GW_";
const TARGET_PROFILES: [&str; 4] = ["desktop", "web", "headless", "acp"];
const PRIMARY_PROFILES: [&str; 2] = ["desktop", "web"];
const DSH_PI_AI_ID: &str = "llm-pi-ai";
const DSH_PI_AI_NAME: &str = "@deepseek-ai/dsh-llm-pi-ai";
const DEFAULT_CONTEXT_WINDOW: u64 = 200_000;
const DEFAULT_MAX_TOKENS: u64 = 64_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshProfileStatus {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub synced_routes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshSyncStatus {
    pub dsh_home: String,
    pub detected: bool,
    pub profiles: Vec<DshProfileStatus>,
    pub shadowed_by_home_patch: bool,
    pub has_header_plugin: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshSyncApplyInput {
    pub gateway_tokens: Vec<String>,
    #[serde(default)]
    pub profile_names: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DshSyncResult {
    pub written_profiles: Vec<String>,
    pub synced_routes: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn dsh_home_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("DSH_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    dirs::home_dir()
        .map(|home| home.join(".dsh"))
        .ok_or_else(|| "Cannot determine user home directory for DSH".to_string())
}

fn path_identity(path: &Path) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.to_path_buf();
    };
    match path.parent().map(fs::canonicalize) {
        Some(Ok(parent)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

fn target_profile_entries(home: &Path, only_names: Option<&[String]>) -> Vec<(String, PathBuf)> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    let filter_set: Option<HashSet<String>> = only_names.map(|names| {
        names
            .iter()
            .map(|n| n.trim().to_ascii_lowercase())
            .filter(|n| !n.is_empty())
            .collect()
    });
    for name in TARGET_PROFILES {
        if let Some(ref set) = filter_set {
            if !set.contains(name) {
                continue;
            }
        }
        let path = home.join("profiles").join(name).join("cordis.patch.yml");
        let include = PRIMARY_PROFILES.contains(&name)
            || path.exists()
            || filter_set.as_ref().is_some_and(|s| s.contains(name));
        if !include {
            continue;
        }
        let identity = path_identity(&path);
        if seen.contains(&identity) {
            continue;
        }
        seen.push(identity);
        out.push((name.to_string(), path));
    }
    out
}

fn yaml_key(value: &str) -> YamlValue {
    YamlValue::String(value.to_string())
}

fn read_patch_sequence(path: &Path) -> Result<Sequence, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text =
        fs::read_to_string(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let parsed: YamlValue = serde_yaml::from_str(&text)
        .map_err(|e| format!("Failed to parse {}: {e}", path.display()))?;
    match parsed {
        YamlValue::Null => Ok(Vec::new()),
        YamlValue::Sequence(seq) => Ok(seq),
        _ => Err(format!(
            "Expected a YAML sequence at top level of {}",
            path.display()
        )),
    }
}

fn entry_id(entry: &YamlValue) -> Option<&str> {
    entry
        .as_mapping()
        .and_then(|map| map.get(yaml_key("id")))
        .and_then(YamlValue::as_str)
}

fn synced_routes_in_patch(path: &Path) -> Vec<String> {
    let Ok(seq) = read_patch_sequence(path) else {
        return Vec::new();
    };
    let Some(entry) = seq.iter().find(|e| entry_id(e) == Some(DSH_PI_AI_ID)) else {
        return Vec::new();
    };
    let Some(providers) = entry
        .as_mapping()
        .and_then(|m| m.get(yaml_key("config")))
        .and_then(YamlValue::as_mapping)
        .and_then(|m| m.get(yaml_key("providers")))
        .and_then(YamlValue::as_mapping)
    else {
        return Vec::new();
    };
    let mut routes: Vec<String> = providers
        .keys()
        .filter_map(YamlValue::as_str)
        .filter(|key| key.starts_with(MANAGED_ROUTE_PREFIX))
        .map(str::to_string)
        .collect();
    routes.sort();
    routes
}

fn is_shadowed_by_home_patch(home: &Path) -> bool {
    let home_patch = home.join("cordis.patch.yml");
    let Ok(seq) = read_patch_sequence(&home_patch) else {
        return false;
    };
    seq.iter().any(|entry| {
        if entry_id(entry) != Some(DSH_PI_AI_ID) {
            return false;
        }
        entry
            .as_mapping()
            .and_then(|m| m.get(yaml_key("config")))
            .is_some_and(|cfg| !cfg.is_null())
    })
}

fn detect_header_plugin(home: &Path) -> bool {
    for profile in PRIMARY_PROFILES {
        let pkg_path = home.join("profiles").join(profile).join("package.json");
        let Ok(raw) = fs::read_to_string(pkg_path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let in_deps = json["dependencies"].as_object().is_some_and(|deps| {
            deps.keys()
                .any(|k| k.contains("dsh-session-header") || k == "dsh-cc-use-provider")
        });
        let in_bundles = json["dsh"]["profile"]["bundles"]
            .as_array()
            .is_some_and(|arr| {
                arr.iter()
                    .filter_map(serde_json::Value::as_str)
                    .any(|s| s.contains("dsh-session-header") || s == "dsh-cc-use-provider")
            });
        if in_deps || in_bundles {
            return true;
        }
    }
    false
}

pub fn dsh_sync_status() -> Result<DshSyncStatus, String> {
    let home = dsh_home_dir()?;
    let detected = home.exists();
    let profiles = target_profile_entries(&home, None)
        .into_iter()
        .map(|(name, path)| {
            let exists = path.exists();
            let synced_routes = if exists {
                synced_routes_in_patch(&path)
            } else {
                Vec::new()
            };
            DshProfileStatus {
                name,
                path: path.display().to_string(),
                exists,
                synced_routes,
            }
        })
        .collect();
    Ok(DshSyncStatus {
        dsh_home: home.display().to_string(),
        detected,
        profiles,
        shadowed_by_home_patch: is_shadowed_by_home_patch(&home),
        has_header_plugin: detect_header_plugin(&home),
    })
}

fn infer_wire_protocol(model: &ClientModel) -> &'static str {
    if let Some(api) = model.api.as_deref() {
        match api {
            "openai-responses" => return "openai-responses",
            "openai-completions" => return "openai-completions",
            "anthropic-messages" => return "anthropic-messages",
            "google-generative-ai" => return "google-generative-ai",
            _ => {}
        }
    }
    let lower = model.id.trim().to_ascii_lowercase();
    let tail = lower.rsplit('/').next().unwrap_or(&lower);
    if tail.contains("claude") {
        "anthropic-messages"
    } else if tail.contains("gemini") {
        "google-generative-ai"
    } else if tail.starts_with("gpt-5")
        || tail.starts_with("gpt-6")
        || tail.starts_with("o1")
        || tail.starts_with("o3")
        || tail.starts_with("o4")
        || tail.contains("codex")
    {
        "openai-responses"
    } else {
        "openai-completions"
    }
}

fn protocol_short_suffix(api: &str) -> &'static str {
    match api {
        "openai-responses" => "responses",
        "openai-completions" => "chat",
        "anthropic-messages" => "anthropic",
        "google-generative-ai" => "gemini",
        _ => "api",
    }
}

fn dsh_base_url(api: &str, proxy_port: u16) -> String {
    let gw = format!("http://127.0.0.1:{proxy_port}");
    match api {
        "anthropic-messages" => gw,
        "google-generative-ai" => format!("{gw}/v1beta"),
        _ => format!("{gw}/v1"),
    }
}

fn slugify(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

fn token_suffix(token: &str) -> String {
    let clean: String = token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .rev()
        .take(4)
        .collect();
    let rev: String = clean.chars().rev().collect();
    if rev.is_empty() {
        "gw".to_string()
    } else {
        rev.to_ascii_lowercase()
    }
}

fn build_reasoning_efforts_yaml(model: &ClientModel) -> Option<YamlValue> {
    if model.supports_reasoning == Some(false) {
        return Some(YamlValue::Bool(false));
    }
    let efforts = model.reasoning_efforts.as_deref().unwrap_or(&[]);
    if !efforts.is_empty() {
        let mut map = Mapping::new();
        map.insert(yaml_key("off"), YamlValue::Null);
        for effort in efforts {
            let trimmed = effort.trim().to_ascii_lowercase();
            if matches!(
                trimmed.as_str(),
                "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            ) {
                map.insert(yaml_key(&trimmed), yaml_key(&trimmed));
            }
        }
        if map.len() > 1 {
            return Some(YamlValue::Mapping(map));
        }
    }
    if model.supports_reasoning == Some(true) {
        let mut map = Mapping::new();
        map.insert(yaml_key("off"), YamlValue::Null);
        for level in ["low", "medium", "high"] {
            map.insert(yaml_key(level), yaml_key(level));
        }
        return Some(YamlValue::Mapping(map));
    }
    None
}

fn build_dsh_model_yaml(model: &ClientModel) -> YamlValue {
    let mut map = Mapping::new();
    let name = if model.display_name.trim().is_empty() {
        model.id.trim()
    } else {
        model.display_name.trim()
    };
    map.insert(yaml_key("id"), yaml_key(model.id.trim()));
    map.insert(yaml_key("name"), yaml_key(name));
    map.insert(
        yaml_key("contextWindow"),
        YamlValue::Number(
            model
                .context_window
                .filter(|&n| n > 0)
                .unwrap_or(DEFAULT_CONTEXT_WINDOW)
                .into(),
        ),
    );
    map.insert(
        yaml_key("maxTokens"),
        YamlValue::Number(
            model
                .max_output_tokens
                .filter(|&n| n > 0)
                .unwrap_or(DEFAULT_MAX_TOKENS)
                .into(),
        ),
    );
    let input = if model.supports_image == Some(true) {
        vec![yaml_key("text"), yaml_key("image")]
    } else {
        vec![yaml_key("text")]
    };
    map.insert(yaml_key("input"), YamlValue::Sequence(input));
    if let Some(efforts) = build_reasoning_efforts_yaml(model) {
        map.insert(yaml_key("reasoningEfforts"), efforts);
    }
    YamlValue::Mapping(map)
}

fn build_dsh_provider_yaml(
    display_name: &str,
    api_key_env: &str,
    api: &str,
    base_url: &str,
    models: &[ClientModel],
) -> YamlValue {
    let mut map = Mapping::new();
    map.insert(yaml_key("displayName"), yaml_key(display_name));
    map.insert(yaml_key("apiKeyEnv"), yaml_key(api_key_env));
    map.insert(yaml_key("api"), yaml_key(api));
    map.insert(yaml_key("baseURL"), yaml_key(base_url));
    let model_seq: Vec<YamlValue> = models.iter().map(build_dsh_model_yaml).collect();
    map.insert(yaml_key("models"), YamlValue::Sequence(model_seq));
    YamlValue::Mapping(map)
}

fn write_file_mode(
    path: &Path,
    bytes: &[u8],
    private: bool,
    create_new: bool,
) -> Result<(), String> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.write(true);
    if create_new {
        opts.create_new(true);
    } else {
        opts.create(true).truncate(true);
    }
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("Failed to open {} for writing: {e}", path.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to set permissions on {}: {e}", path.display()))?;
    }
    Ok(())
}

fn write_atomic_with_backup(path: &Path, content: &str, private: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {}: {e}", parent.display()))?;
    }
    if path.exists() {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "Invalid target filename".to_string())?;
        let backup_path = path.with_file_name(format!("{file_name}.cc-use.bak"));
        let existing_bytes = fs::read(path)
            .map_err(|e| format!("Failed to read {} for backup: {e}", path.display()))?;
        write_file_mode(&backup_path, &existing_bytes, private, false)?;
    }
    let tmp_path = path.with_extension(format!("tmp.{}", nanoid::nanoid!(6)));
    write_file_mode(&tmp_path, content.as_bytes(), private, true)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to persist {}: {err}", path.display()));
    }
    Ok(())
}

fn update_credentials_file(
    home: &Path,
    next_refs: &BTreeMap<String, String>,
) -> Result<(), String> {
    let cred_path = home.join(".credentials.yaml");
    if next_refs.is_empty() && !cred_path.exists() {
        return Ok(());
    }
    let mut root = if cred_path.exists() {
        let raw = fs::read_to_string(&cred_path)
            .map_err(|e| format!("Failed to read {}: {e}", cred_path.display()))?;
        if raw.trim().is_empty() {
            Mapping::new()
        } else {
            let parsed: YamlValue = serde_yaml::from_str(&raw)
                .map_err(|e| format!("Failed to parse {}: {e}", cred_path.display()))?;
            match parsed {
                YamlValue::Null => Mapping::new(),
                YamlValue::Mapping(map) => map,
                _ => {
                    return Err(format!(
                        "Expected a YAML mapping at top level of {}",
                        cred_path.display()
                    ))
                }
            }
        }
    } else {
        Mapping::new()
    };

    let refs_key = yaml_key("refs");
    let mut refs_map = match root.remove(&refs_key) {
        Some(YamlValue::Mapping(map)) => map,
        Some(YamlValue::Null) | None => Mapping::new(),
        Some(_) => {
            return Err(format!(
                "Expected 'refs' to be a mapping in {}",
                cred_path.display()
            ))
        }
    };

    let stale_keys: Vec<YamlValue> = refs_map
        .keys()
        .filter(|k| {
            k.as_str()
                .is_some_and(|s| s.starts_with(CREDENTIAL_REF_PREFIX))
        })
        .cloned()
        .collect();
    for key in stale_keys {
        refs_map.remove(&key);
    }
    for (env_name, token) in next_refs {
        refs_map.insert(yaml_key(env_name), yaml_key(token));
    }
    root.insert(refs_key, YamlValue::Mapping(refs_map));

    let serialized = serde_yaml::to_string(&YamlValue::Mapping(root))
        .map_err(|e| format!("Failed to encode DSH credentials YAML: {e}"))?;
    write_atomic_with_backup(&cred_path, &serialized, true)
}

fn update_profile_patch_file(
    path: &Path,
    managed_providers: &BTreeMap<String, YamlValue>,
) -> Result<bool, String> {
    if managed_providers.is_empty() && !path.exists() {
        return Ok(false);
    }
    let mut seq = read_patch_sequence(path)?;
    let existing_idx = seq.iter().position(|e| entry_id(e) == Some(DSH_PI_AI_ID));

    if managed_providers.is_empty() {
        let has_managed = existing_idx
            .and_then(|idx| seq[idx].as_mapping())
            .and_then(|m| m.get(yaml_key("config")))
            .and_then(YamlValue::as_mapping)
            .and_then(|m| m.get(yaml_key("providers")))
            .and_then(YamlValue::as_mapping)
            .is_some_and(|providers| {
                providers
                    .keys()
                    .filter_map(YamlValue::as_str)
                    .any(|k| k.starts_with(MANAGED_ROUTE_PREFIX))
            });
        if !has_managed {
            return Ok(false);
        }
    }

    let mut entry_map = match existing_idx {
        Some(idx) => match seq[idx].clone() {
            YamlValue::Mapping(m) => m,
            _ => {
                return Err(format!(
                    "Expected mapping for '{}' entry in {}",
                    DSH_PI_AI_ID,
                    path.display()
                ))
            }
        },
        None => {
            let mut m = Mapping::new();
            m.insert(yaml_key("id"), yaml_key(DSH_PI_AI_ID));
            m.insert(yaml_key("name"), yaml_key(DSH_PI_AI_NAME));
            m
        }
    };

    let config_key = yaml_key("config");
    let mut config_map = match entry_map.remove(&config_key) {
        Some(YamlValue::Mapping(m)) => m,
        Some(YamlValue::Null) | None => Mapping::new(),
        Some(_) => {
            return Err(format!(
                "Expected 'config' mapping in '{}' of {}",
                DSH_PI_AI_ID,
                path.display()
            ))
        }
    };

    let providers_key = yaml_key("providers");
    let mut providers_map = match config_map.remove(&providers_key) {
        Some(YamlValue::Mapping(m)) => m,
        Some(YamlValue::Null) | None => Mapping::new(),
        Some(_) => {
            return Err(format!(
                "Expected 'config.providers' mapping in '{}' of {}",
                DSH_PI_AI_ID,
                path.display()
            ))
        }
    };

    let stale_keys: Vec<YamlValue> = providers_map
        .keys()
        .filter(|k| {
            k.as_str()
                .is_some_and(|s| s.starts_with(MANAGED_ROUTE_PREFIX))
        })
        .cloned()
        .collect();
    for key in stale_keys {
        providers_map.remove(&key);
    }
    for (route_key, provider_val) in managed_providers {
        providers_map.insert(yaml_key(route_key), provider_val.clone());
    }

    config_map.insert(providers_key, YamlValue::Mapping(providers_map));
    entry_map.insert(config_key, YamlValue::Mapping(config_map));
    let next_entry = YamlValue::Mapping(entry_map);

    match existing_idx {
        Some(idx) => seq[idx] = next_entry,
        None => seq.push(next_entry),
    }

    let serialized = serde_yaml::to_string(&YamlValue::Sequence(seq))
        .map_err(|e| format!("Failed to encode DSH patch YAML: {e}"))?;
    write_atomic_with_backup(path, &serialized, false)?;
    Ok(true)
}

pub fn dsh_sync_apply(
    db: &Database,
    gateway_tokens: Vec<String>,
    profile_names: Option<Vec<String>>,
) -> Result<DshSyncResult, String> {
    if gateway_tokens.is_empty() {
        return Err("Select at least one gateway to sync to DSH".to_string());
    }
    let home = dsh_home_dir()?;
    let proxy_port: u16 = db
        .settings_get()
        .ok()
        .and_then(|s| u16::try_from(s.proxy_port).ok())
        .filter(|p| *p > 0)
        .unwrap_or(12345);
    let models_dev_index = crate::services::models_dev::cached_index_sync();
    let has_header_plugin = detect_header_plugin(&home);

    let mut managed_providers: BTreeMap<String, YamlValue> = BTreeMap::new();
    let mut cred_refs: BTreeMap<String, String> = BTreeMap::new();
    let mut used_route_keys: HashSet<String> = HashSet::new();
    let mut used_cred_refs: HashSet<String> = HashSet::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut opencode_go_warned = false;

    for token in &gateway_tokens {
        let gateway: Gateway = db
            .gateway_get(token)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                format!(
                    "Selected gateway was not found (ref: …{})",
                    token_suffix(token)
                )
            })?;
        if !gateway.is_active {
            return Err(format!("Gateway '{}' is disabled", gateway.display_name));
        }
        let provider = db
            .provider_get(&gateway.provider_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Provider not found for gateway '{}'", gateway.display_name))?;

        let saved_catalog = db.provider_model_catalog_get(&provider.id)?;
        if saved_catalog.models.is_empty() {
            return Err(format!(
                "Provider '{}' has an empty model catalog; add models before syncing to DSH",
                provider.name
            ));
        }
        let models = if let Some(ref index) = models_dev_index {
            let pref = crate::services::models_dev::get_provider_preference(db, &provider.id)
                .ok()
                .flatten();
            let resolved_pid =
                crate::services::models_dev::resolve_provider_id(index, &provider, pref.as_deref());
            crate::services::models_dev::enrich_client_models(
                saved_catalog.models,
                index,
                resolved_pid.as_deref(),
            )
        } else {
            saved_catalog.models
        };

        let effective_upstream = gateway
            .connection_config
            .base_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&provider.base_url);
        if !has_header_plugin
            && !opencode_go_warned
            && gateway_model_policy::is_opencode_go_upstream(Some(&provider), effective_upstream)
        {
            opencode_go_warned = true;
            warnings.push(
                "Synced an OpenCode Go gateway without a DSH session-header plugin detected; enable your session header plugin in DSH if dynamic x-opencode-session headers are required.".to_string(),
            );
        }

        let mut base_slug = slugify(&gateway.display_name, 28);
        if base_slug.is_empty() {
            base_slug = slugify(&provider.name, 28);
        }
        if base_slug.is_empty() {
            base_slug = "gateway".to_string();
        }
        let gw_suffix = token_suffix(&gateway.session_token);

        let mut cred_key = format!(
            "{}{}_API_KEY",
            CREDENTIAL_REF_PREFIX,
            base_slug.to_ascii_uppercase().replace('-', "_")
        );
        if !used_cred_refs.insert(cred_key.clone()) {
            cred_key = format!(
                "{}{}_{}_API_KEY",
                CREDENTIAL_REF_PREFIX,
                base_slug.to_ascii_uppercase().replace('-', "_"),
                gw_suffix.to_ascii_uppercase()
            );
            used_cred_refs.insert(cred_key.clone());
        }
        cred_refs.insert(cred_key.clone(), gateway.session_token.clone());

        let mut groups: BTreeMap<&'static str, Vec<ClientModel>> = BTreeMap::new();
        for model in models {
            let api = infer_wire_protocol(&model);
            groups.entry(api).or_default().push(model);
        }

        let multi_proto = groups.len() > 1;
        for (api, group_models) in groups {
            let mut route_key = if multi_proto {
                format!(
                    "{}{}-{}",
                    MANAGED_ROUTE_PREFIX,
                    base_slug,
                    protocol_short_suffix(api)
                )
            } else {
                format!("{}{}", MANAGED_ROUTE_PREFIX, base_slug)
            };
            if !used_route_keys.insert(route_key.clone()) {
                route_key = format!("{route_key}-{gw_suffix}");
                used_route_keys.insert(route_key.clone());
            }
            let display_name = if multi_proto {
                format!("{} ({})", gateway.display_name, protocol_short_suffix(api))
            } else {
                gateway.display_name.clone()
            };
            let base_url = dsh_base_url(api, proxy_port);
            managed_providers.insert(
                route_key,
                build_dsh_provider_yaml(&display_name, &cred_key, api, &base_url, &group_models),
            );
        }
    }

    if is_shadowed_by_home_patch(&home) {
        warnings.push(
            "~/.dsh/cordis.patch.yml overrides llm-pi-ai; remove the home-level llm-pi-ai config if DSH ignores profile routes.".to_string(),
        );
    }

    update_credentials_file(&home, &cred_refs)?;
    let targets = target_profile_entries(&home, profile_names.as_deref());
    let mut written_profiles = Vec::new();
    for (name, path) in targets {
        if update_profile_patch_file(&path, &managed_providers)? {
            written_profiles.push(name);
        }
    }

    Ok(DshSyncResult {
        written_profiles,
        synced_routes: managed_providers.keys().cloned().collect(),
        warnings,
    })
}

pub fn dsh_sync_remove(profile_names: Option<Vec<String>>) -> Result<DshSyncResult, String> {
    let home = dsh_home_dir()?;
    let empty_providers = BTreeMap::new();
    let empty_creds = BTreeMap::new();
    update_credentials_file(&home, &empty_creds)?;

    let targets = target_profile_entries(&home, profile_names.as_deref());
    let mut written_profiles = Vec::new();
    for (name, path) in targets {
        if update_profile_patch_file(&path, &empty_providers)? {
            written_profiles.push(name);
        }
    }
    Ok(DshSyncResult {
        written_profiles,
        synced_routes: Vec::new(),
        warnings: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_efforts_emits_mapping_or_false_matching_dsh_schema() {
        let disabled = ClientModel {
            id: "m-off".into(),
            supports_reasoning: Some(false),
            reasoning_efforts: Some(vec!["low".into()]),
            ..Default::default()
        };
        assert_eq!(
            build_reasoning_efforts_yaml(&disabled),
            Some(YamlValue::Bool(false))
        );

        let with_efforts = ClientModel {
            id: "m-think".into(),
            supports_reasoning: Some(true),
            reasoning_efforts: Some(vec!["none".into(), "low".into(), "high".into()]),
            ..Default::default()
        };
        let mapped = build_reasoning_efforts_yaml(&with_efforts).unwrap();
        let mapping = mapped.as_mapping().expect("must be mapping");
        assert_eq!(mapping.get(yaml_key("off")), Some(&YamlValue::Null));
        assert_eq!(mapping.get(yaml_key("low")), Some(&yaml_key("low")));
        assert_eq!(mapping.get(yaml_key("high")), Some(&yaml_key("high")));
        assert!(mapping.get(yaml_key("none")).is_none());
    }

    #[test]
    fn update_profile_patch_preserves_other_entries_and_non_cc_use_providers() {
        let dir = tempfile::tempdir().unwrap();
        let patch_path = dir.path().join("profiles/desktop/cordis.patch.yml");
        fs::create_dir_all(patch_path.parent().unwrap()).unwrap();
        fs::write(
            &patch_path,
            r#"- id: agent-default-model
  name: "@deepseek-ai/dsh-agent-default-model"
  config:
    provider: deepseek-account
- id: llm-pi-ai
  name: "@deepseek-ai/dsh-llm-pi-ai"
  config:
    providers:
      user-custom:
        displayName: User Custom
        apiKeyEnv: USER_KEY
        api: openai-responses
        baseURL: https://user.example.com/v1
        models: []
      cc-use-old:
        displayName: Old Synced
        apiKeyEnv: CC_USE_GW_OLD_API_KEY
        api: openai-completions
        baseURL: http://127.0.0.1:12345/v1
        models: []
"#,
        )
        .unwrap();

        let mut next = BTreeMap::new();
        next.insert(
            "cc-use-work".to_string(),
            build_dsh_provider_yaml(
                "Work",
                "CC_USE_GW_WORK_API_KEY",
                "anthropic-messages",
                "http://127.0.0.1:12345",
                &[ClientModel {
                    id: "claude-sonnet-4-6".into(),
                    display_name: "Claude Sonnet 4.6".into(),
                    context_window: Some(1_000_000),
                    max_output_tokens: Some(64_000),
                    supports_image: Some(true),
                    supports_reasoning: Some(true),
                    reasoning_efforts: Some(vec!["low".into(), "high".into()]),
                    api: Some("anthropic-messages".into()),
                }],
            ),
        );

        assert!(update_profile_patch_file(&patch_path, &next).unwrap());
        let seq = read_patch_sequence(&patch_path).unwrap();
        assert_eq!(seq.len(), 2);
        assert_eq!(entry_id(&seq[0]), Some("agent-default-model"));
        let pi = seq[1].as_mapping().unwrap();
        let providers = pi
            .get(yaml_key("config"))
            .unwrap()
            .as_mapping()
            .unwrap()
            .get(yaml_key("providers"))
            .unwrap()
            .as_mapping()
            .unwrap();
        assert!(providers.contains_key(yaml_key("user-custom")));
        assert!(!providers.contains_key(yaml_key("cc-use-old")));
        assert!(providers.contains_key(yaml_key("cc-use-work")));
    }

    #[test]
    fn dsh_base_url_matches_pi_ai_conventions() {
        assert_eq!(
            dsh_base_url("anthropic-messages", 12345),
            "http://127.0.0.1:12345"
        );
        assert_eq!(
            dsh_base_url("google-generative-ai", 12345),
            "http://127.0.0.1:12345/v1beta"
        );
        assert_eq!(
            dsh_base_url("openai-responses", 12345),
            "http://127.0.0.1:12345/v1"
        );
    }
}
