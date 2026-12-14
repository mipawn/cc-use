//! Client catalogs and gateway forwarding are independent per launchpad.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub fn client_key(kind: &str) -> &str {
    match kind {
        "claude" | "claude_code" => "claude_code",
        "codex-app" | "codex" => "codex",
        other => other,
    }
}

pub fn remove_retired_rules(value: &mut Value) -> bool {
    let mut changed = false;
    if let Some(object) = value.as_object_mut() {
        changed |= object.remove("modelOverrides").is_some();
        if let Some(clients) = object.get_mut("clients").and_then(Value::as_object_mut) {
            for client in clients.values_mut() {
                if let Some(upstream) = client.get_mut("upstream").and_then(Value::as_object_mut) {
                    changed |= upstream.remove("modelOverrides").is_some();
                }
            }
        }
    }
    changed
}

pub fn sanitize_mapping(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let Ok(mut value) = serde_json::from_str::<Value>(raw) else {
        return Some(raw.to_string());
    };
    remove_retired_rules(&mut value);
    if value.as_object().is_some_and(|object| object.is_empty()) {
        None
    } else {
        Some(value.to_string())
    }
}

/// Model id for Claude Code's local auto mode classifier, when the key opted
/// into compatibility. `None` unless the key enables it and names a model:
/// an empty value would leave the classifier on Claude's default model, which
/// a third-party provider usually cannot serve.
pub fn auto_mode_classifier_model(mapping: Option<&str>) -> Option<String> {
    let upstream = upstream_mapping(mapping?, "claude_code")?;
    let value: Value = serde_json::from_str(&upstream).ok()?;
    let auto = &value["autoMode"];
    if !auto["enabled"].as_bool().unwrap_or(false) {
        return None;
    }
    auto["model"]
        .as_str()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

pub fn upstream_mapping(mapping: &str, kind: &str) -> Option<String> {
    let mut value: Value = serde_json::from_str(mapping).ok()?;
    remove_retired_rules(&mut value);
    let key = client_key(kind);
    if value["version"] == 2 {
        return Some(
            value["clients"][key]["upstream"]
                .as_object()
                .cloned()
                .map(Value::Object)
                .unwrap_or_else(|| json!({}))
                .to_string(),
        );
    }
    let target = if matches!(key, "codex" | "grok") {
        value[key].as_str()
    } else {
        None
    };
    if let Some(target) = target.filter(|model| !model.trim().is_empty()) {
        return Some(json!({"mode":"fixed","model":target}).to_string());
    }
    if key == "claude_code" {
        return Some(json!({"mode":"family","haiku":value["haiku"],"sonnet":value["sonnet"],"opus":value["opus"],"autoMode":value["autoMode"]}).to_string());
    }
    Some(json!({"mode":"follow"}).to_string())
}

pub const ONE_M_CONTEXT_THRESHOLD: u64 = 1_000_000;

pub const VALID_REASONING_EFFORTS: [&str; 7] =
    ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Normalize reasoning efforts to canonical lowercase values, preserving order and deduplicating.
pub fn normalize_reasoning_efforts(efforts: Option<Vec<String>>) -> Option<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let normalized: Vec<String> = efforts?
        .into_iter()
        .filter_map(|raw| {
            let trimmed = raw.trim().to_ascii_lowercase();
            (VALID_REASONING_EFFORTS.contains(&trimmed.as_str()) && seen.insert(trimmed.clone()))
                .then_some(trimmed)
        })
        .collect();
    (!normalized.is_empty()).then_some(normalized)
}

pub const VALID_MODEL_PROTOCOLS: [&str; 4] = [
    "openai-responses",
    "openai-completions",
    "anthropic-messages",
    "google-generative-ai",
];

pub fn normalize_model_protocol(api: Option<String>) -> Option<String> {
    let raw = api?.trim().to_ascii_lowercase();
    VALID_MODEL_PROTOCOLS.contains(&raw.as_str()).then_some(raw)
}

const ENDPOINT_TYPE_PRIORITY: [&str; 4] = ["openai-response", "anthropic", "openai", "gemini"];

fn endpoint_type_to_protocol(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "openai-response" | "openai-responses" => Some("openai-responses"),
        "openai" | "openai-completions" => Some("openai-completions"),
        "anthropic" | "anthropic-messages" => Some("anthropic-messages"),
        "gemini" | "google-generative-ai" => Some("google-generative-ai"),
        _ => None,
    }
}

fn protocol_to_endpoint_type(api: &str) -> Option<&'static str> {
    match api.trim().to_ascii_lowercase().as_str() {
        "openai-responses" => Some("openai-response"),
        "openai-completions" => Some("openai"),
        "anthropic-messages" => Some("anthropic"),
        "google-generative-ai" => Some("gemini"),
        _ => None,
    }
}

fn extract_supported_endpoint_protocol(entry: &Value) -> Option<String> {
    let types = entry["supported_endpoint_types"]
        .as_array()
        .or_else(|| entry["supportedEndpoints"].as_array())?;
    for preferred in ENDPOINT_TYPE_PRIORITY {
        if types
            .iter()
            .filter_map(Value::as_str)
            .any(|item| item.trim().eq_ignore_ascii_case(preferred))
        {
            if let Some(mapped) = endpoint_type_to_protocol(preferred) {
                return Some(mapped.to_string());
            }
        }
    }
    types
        .iter()
        .filter_map(Value::as_str)
        .find_map(endpoint_type_to_protocol)
        .map(str::to_string)
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientModel {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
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
    pub api: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawClientModel {
    id: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    supports1m: bool,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    max_output_tokens: Option<u64>,
    #[serde(default)]
    supports_image: Option<bool>,
    #[serde(default)]
    supports_reasoning: Option<bool>,
    #[serde(default)]
    reasoning_efforts: Option<Vec<String>>,
    #[serde(default)]
    api: Option<String>,
}

impl From<RawClientModel> for ClientModel {
    fn from(raw: RawClientModel) -> Self {
        let context_window = raw
            .context_window
            .filter(|v| *v > 0)
            .or_else(|| raw.supports1m.then_some(ONE_M_CONTEXT_THRESHOLD));
        let reasoning_efforts = if raw.supports_reasoning == Some(false) {
            None
        } else {
            normalize_reasoning_efforts(raw.reasoning_efforts)
        };
        let supports_reasoning = raw
            .supports_reasoning
            .or_else(|| reasoning_efforts.as_ref().map(|_| true));
        Self {
            id: raw.id,
            display_name: raw.display_name,
            context_window,
            max_output_tokens: raw.max_output_tokens.filter(|v| *v > 0),
            supports_image: raw.supports_image,
            supports_reasoning,
            reasoning_efforts,
            api: normalize_model_protocol(raw.api),
        }
    }
}

impl<'de> Deserialize<'de> for ClientModel {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RawClientModel::deserialize(deserializer).map(ClientModel::from)
    }
}

impl ClientModel {
    pub fn is_1m_context(&self) -> bool {
        self.context_window
            .is_some_and(|ctx| ctx >= ONE_M_CONTEXT_THRESHOLD)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractedModelMetadata {
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub supports_image: Option<bool>,
    pub supports_reasoning: Option<bool>,
    pub reasoning_efforts: Option<Vec<String>>,
    pub api: Option<String>,
}

fn positive_u64(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| *n > 0)
}

fn parse_modality_array(value: &Value) -> Option<bool> {
    let items = value.as_array()?;
    let modalities: Vec<&str> = items
        .iter()
        .filter_map(|item| item.as_str().map(str::trim))
        .filter(|s| !s.is_empty())
        .collect();
    if modalities.is_empty() {
        return None;
    }
    Some(
        modalities
            .iter()
            .any(|item| item.eq_ignore_ascii_case("image")),
    )
}

fn parse_modality_string(value: &Value) -> Option<bool> {
    let raw = value.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let input_part = raw.split("->").next().unwrap_or(raw);
    let tokens: Vec<&str> = input_part
        .split(['+', ',', '|', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    Some(tokens.iter().any(|t| t.eq_ignore_ascii_case("image")))
}

fn extract_reasoning_efforts(entry: &Value) -> Option<Vec<String>> {
    for candidate in [&entry["reasoningEfforts"], &entry["reasoning_efforts"]] {
        if let Some(items) = candidate.as_array() {
            let values: Vec<String> = items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect();
            if let Some(normalized) = normalize_reasoning_efforts(Some(values)) {
                return Some(normalized);
            }
        }
    }
    if let Some(levels) = entry["supported_reasoning_levels"].as_array() {
        let values: Vec<String> = levels
            .iter()
            .filter_map(|level| {
                level["effort"]
                    .as_str()
                    .or_else(|| level.as_str())
                    .map(str::to_string)
            })
            .collect();
        if let Some(normalized) = normalize_reasoning_efforts(Some(values)) {
            return Some(normalized);
        }
    }
    if let Some(options) = entry["reasoning_options"].as_array() {
        for option in options {
            if option["type"].as_str() == Some("effort") {
                if let Some(items) = option["values"].as_array() {
                    let values: Vec<String> = items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect();
                    if let Some(normalized) = normalize_reasoning_efforts(Some(values)) {
                        return Some(normalized);
                    }
                }
            }
        }
    }
    None
}

/// Extract positive integer context-window and max-output capacities from an
/// upstream `/v1/models` entry, covering OpenCode Go (`limit.context` /
/// `limit.output`), OpenAI/Anthropic/vLLM/OpenRouter (`context_window`,
/// `context_length`, `max_output_tokens`, `max_tokens`,
/// `top_provider.max_completion_tokens`), Gemini (`inputTokenLimit` /
/// `outputTokenLimit`), and camelCase internal entries.
pub fn extract_model_capacities(entry: &Value) -> (Option<u64>, Option<u64>) {
    let context_window = [
        &entry["contextWindow"],
        &entry["context_window"],
        &entry["context_length"],
        &entry["max_input_tokens"],
        &entry["limit"]["context"],
        &entry["inputTokenLimit"],
    ]
    .into_iter()
    .find_map(positive_u64)
    .or_else(|| (entry["supports1m"].as_bool() == Some(true)).then_some(ONE_M_CONTEXT_THRESHOLD));

    let max_output_tokens = [
        &entry["maxOutputTokens"],
        &entry["max_output_tokens"],
        &entry["max_output_length"],
        &entry["maxTokens"],
        &entry["max_tokens"],
        &entry["limit"]["output"],
        &entry["top_provider"]["max_completion_tokens"],
        &entry["outputTokenLimit"],
    ]
    .into_iter()
    .find_map(positive_u64);

    (context_window, max_output_tokens)
}

/// Whether an upstream `/models` entry represents a non-chat model (image
/// generation, video, speech/audio, embedding, rerank) that is usually hidden
/// by default when importing chat/coding models.
pub fn is_non_chat_model_entry(entry: &Value) -> bool {
    const NON_CHAT_ENDPOINT_TYPES: &[&str] = &[
        "image-generation",
        "openai-video",
        "embeddings",
        "jina-rerank",
    ];
    const NON_CHAT_MODEL_TYPES: &[&str] = &[
        "embedding",
        "embeddings",
        "image",
        "speech",
        "audio",
        "video",
        "rerank",
    ];
    if let Some(first_ep) = entry["supported_endpoint_types"]
        .as_array()
        .or_else(|| entry["supportedEndpoints"].as_array())
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
    {
        if NON_CHAT_ENDPOINT_TYPES
            .iter()
            .any(|t| first_ep.trim().eq_ignore_ascii_case(t))
        {
            return true;
        }
    }
    if let Some(model_type) = entry["type"].as_str() {
        if NON_CHAT_MODEL_TYPES
            .iter()
            .any(|t| model_type.trim().eq_ignore_ascii_case(t))
        {
            return true;
        }
    }
    false
}

/// Extract full model capabilities (capacities, image modality, reasoning & effort levels)
/// from an upstream `/v1/models` or stored JSON entry. Never infers image support from
/// `attachment`, which includes non-image files (e.g. PDF/audio).
pub fn extract_model_metadata(entry: &Value) -> ExtractedModelMetadata {
    let (context_window, max_output_tokens) = extract_model_capacities(entry);

    let supports_image = parse_modality_array(&entry["modalities"]["input"])
        .or_else(|| parse_modality_array(&entry["input_modalities"]))
        .or_else(|| parse_modality_array(&entry["architecture"]["input_modalities"]))
        .or_else(|| parse_modality_string(&entry["architecture"]["modality"]))
        .or_else(|| {
            [
                &entry["supportsImage"],
                &entry["supports_image"],
                &entry["supports_vision"],
                &entry["vision"],
            ]
            .into_iter()
            .find_map(Value::as_bool)
        });

    let reasoning_efforts = extract_reasoning_efforts(entry);
    let has_reasoning_options = entry["reasoning_options"]
        .as_array()
        .is_some_and(|opts| !opts.is_empty());
    let supports_reasoning = [
        &entry["supportsReasoning"],
        &entry["supports_reasoning"],
        &entry["reasoning"],
    ]
    .into_iter()
    .find_map(Value::as_bool)
    .or_else(|| (reasoning_efforts.is_some() || has_reasoning_options).then_some(true));

    let api = normalize_model_protocol(entry["api"].as_str().map(str::to_string))
        .or_else(|| extract_supported_endpoint_protocol(entry));

    ExtractedModelMetadata {
        context_window,
        max_output_tokens,
        supports_image,
        supports_reasoning,
        reasoning_efforts,
        api,
    }
}

/// Attach saved model capacities to a `/v1/models` response item in both
/// flat (`context_window` / `max_output_tokens`) and nested (`limit`) shapes
/// so DSH (`dsh-llm-pi-ai`), OpenCode, and OpenAI-compatible clients all read
/// them automatically without guessing.
pub fn attach_model_capacities(
    item: &mut Value,
    context_window: Option<u64>,
    max_output_tokens: Option<u64>,
) {
    let context = context_window.filter(|v| *v > 0);
    let output = max_output_tokens.filter(|v| *v > 0);
    let Some(obj) = item.as_object_mut() else {
        return;
    };
    if let Some(ctx) = context {
        obj.insert("context_window".into(), json!(ctx));
    }
    if let Some(out) = output {
        obj.insert("max_output_tokens".into(), json!(out));
    }
    if context.is_some() || output.is_some() {
        let mut limit = serde_json::Map::new();
        if let Some(ctx) = context {
            limit.insert("context".into(), json!(ctx));
        }
        if let Some(out) = output {
            limit.insert("output".into(), json!(out));
        }
        obj.insert("limit".into(), Value::Object(limit));
    }
}

/// Attach capacities, image modalities, and reasoning levels to a `/v1/models` entry.
pub fn attach_model_metadata(item: &mut Value, model: &ClientModel) {
    attach_model_capacities(item, model.context_window, model.max_output_tokens);
    let Some(obj) = item.as_object_mut() else {
        return;
    };
    if let Some(supports_image) = model.supports_image {
        let input_modalities = if supports_image {
            json!(["text", "image"])
        } else {
            json!(["text"])
        };
        obj.insert("input_modalities".into(), input_modalities.clone());
        obj.insert(
            "modalities".into(),
            json!({
                "input": input_modalities,
                "output": ["text"]
            }),
        );
    }
    if model.supports_reasoning.is_some() || model.reasoning_efforts.is_some() {
        obj.insert(
            "reasoning".into(),
            json!(model.supports_reasoning.unwrap_or(true)),
        );
    }
    if model.supports_reasoning != Some(false) {
        if let Some(efforts) = model.reasoning_efforts.as_ref().filter(|e| !e.is_empty()) {
            let levels: Vec<Value> = efforts
                .iter()
                .map(|effort| {
                    json!({
                        "effort": effort,
                        "description": format!("{effort} reasoning effort")
                    })
                })
                .collect();
            obj.insert("supported_reasoning_levels".into(), Value::Array(levels));
            obj.insert(
                "reasoning_options".into(),
                json!([{ "type": "effort", "values": efforts }]),
            );
        }
    }
    if let Some(api) = normalize_model_protocol(model.api.clone()) {
        obj.insert("api".into(), json!(api));
        if let Some(endpoint_type) = protocol_to_endpoint_type(&api) {
            obj.insert("supported_endpoint_types".into(), json!([endpoint_type]));
        }
    }
}

/// Desktop role slots. Each exposes one catalog model under a canonical
/// Claude route id so Claude Desktop's tier and effort detection apply.
pub const CLIENT_ROLES: [&str; 4] = ["sonnet", "opus", "haiku", "fable"];

/// Canonical route id per Desktop role, verified against the installed app's
/// validation and capability tables.
pub fn role_route_id(role: &str) -> Option<&'static str> {
    match role {
        "sonnet" => Some("claude-sonnet-5"),
        "opus" => Some("claude-opus-5"),
        "haiku" => Some("claude-haiku-4-5"),
        "fable" => Some("claude-fable-5"),
        _ => None,
    }
}

/// Role → model id, from `clients.<kind>.catalog.roles`.
pub fn client_roles(
    mapping: Option<&str>,
    kind: &str,
) -> std::collections::BTreeMap<String, String> {
    let Some(value) = mapping.and_then(|raw| serde_json::from_str::<Value>(raw).ok()) else {
        return std::collections::BTreeMap::new();
    };
    let scope = &value["clients"][client_key(kind)];
    let raw = scope["catalog"].get("roles").unwrap_or(&scope["roles"]);
    let Some(object) = raw.as_object() else {
        return std::collections::BTreeMap::new();
    };
    object
        .iter()
        .filter_map(|(role, model)| {
            let role = role.trim();
            let model = model.as_str()?.trim();
            if !CLIENT_ROLES.contains(&role) || model.is_empty() {
                return None;
            }
            Some((role.to_string(), model.to_string()))
        })
        .collect()
}

/// A model id that Claude's clients recognize without any namespacing.
fn carries_anthropic_token(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("claude") || lower.contains("anthropic")
}

/// One assigned role, resolved into the route id the clients understand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientRoleEntry {
    pub role: String,
    pub route: String,
    pub upstream: String,
    pub display_name: String,
    pub supports_1m: bool,
}

/// Assigned role slots, in the stable sonnet/opus/haiku/fable order.
/// Only Claude Desktop has roles. Metadata (`display_name`, `supports_1m`) is
/// resolved from the provider's saved model catalog first, with legacy client
/// models as fallback for callers that do not pass a provider catalog.
pub fn client_role_entries(mapping: Option<&str>, kind: &str) -> Vec<ClientRoleEntry> {
    client_role_entries_with_catalog(mapping, kind, &[])
}

pub fn client_role_entries_with_catalog(
    mapping: Option<&str>,
    kind: &str,
    provider_models: &[ClientModel],
) -> Vec<ClientRoleEntry> {
    // Claude Desktop is the client whose menu and tier resolution are built
    // from role slots; Claude Code gets its tiers through startup variables
    // instead, so it has no role entries here.
    if client_key(kind) != "claude_desktop" {
        return Vec::new();
    }
    let roles = client_roles(mapping, kind);
    if roles.is_empty() {
        return Vec::new();
    }
    let legacy_models = client_models(mapping, kind);
    let mut entries = Vec::new();
    for role in CLIENT_ROLES {
        let Some(upstream) = roles
            .get(role)
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty())
        else {
            continue;
        };
        let Some(route) = role_route_id(role) else {
            continue;
        };
        let model = provider_models
            .iter()
            .find(|model| model.id == upstream)
            .or_else(|| legacy_models.iter().find(|model| model.id == upstream));
        entries.push(ClientRoleEntry {
            role: role.to_string(),
            route: route.to_string(),
            display_name: model
                .map(|model| model.display_name.trim())
                .filter(|name| !name.is_empty())
                .unwrap_or(&upstream)
                .to_string(),
            supports_1m: model.is_some_and(ClientModel::is_1m_context),
            upstream,
        });
    }
    entries
}

pub fn client_models(mapping: Option<&str>, kind: &str) -> Vec<ClientModel> {
    let Some(value) = mapping.and_then(|raw| serde_json::from_str::<Value>(raw).ok()) else {
        return vec![];
    };
    let scope = &value["clients"][client_key(kind)];
    let raw = scope["catalog"].get("models").unwrap_or(&scope["models"]);
    let mut seen = std::collections::HashSet::new();
    raw.as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry["id"].as_str()?.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                return None;
            }
            let name = entry["displayName"]
                .as_str()
                .or_else(|| entry["display_name"].as_str())
                .unwrap_or("")
                .trim();
            let meta = extract_model_metadata(entry);
            Some(ClientModel {
                id: id.to_string(),
                display_name: if name.is_empty() {
                    id.to_string()
                } else {
                    name.to_string()
                },
                context_window: meta.context_window,
                max_output_tokens: meta.max_output_tokens,
                supports_image: meta.supports_image,
                supports_reasoning: meta.supports_reasoning,
                reasoning_efforts: meta.reasoning_efforts,
                api: meta.api,
            })
        })
        .collect()
}

pub fn catalog_mode(mapping: Option<&str>, kind: &str) -> &'static str {
    let Some(value) = mapping.and_then(|raw| serde_json::from_str::<Value>(raw).ok()) else {
        return "provider";
    };
    let scope = &value["clients"][client_key(kind)];
    match scope["catalog"]["mode"].as_str() {
        Some("custom") => "custom",
        Some("append") => "append",
        Some(_) => "provider",
        None if !client_models(mapping, kind).is_empty() => "custom",
        None => "provider",
    }
}

pub fn client_default_model(mapping: Option<&str>, kind: &str) -> Option<String> {
    let value: Value = serde_json::from_str(mapping?).ok()?;
    let key = client_key(kind);
    let model = if key == "grok" {
        if value["version"] == 2 {
            &value["clients"][key]["model"]
        } else {
            &value["grok"]
        }
    } else {
        &value["clients"][key]["catalog"]["defaultModel"]
    };
    model
        .as_str()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

pub fn grok_client_model(mapping: Option<&str>) -> Option<String> {
    client_default_model(mapping, "grok")
}

pub fn effective_catalog(
    mapping: Option<&str>,
    kind: &str,
    provider: Option<&Value>,
) -> Result<Value, String> {
    effective_catalog_ex(mapping, kind, provider).map(|(catalog, _)| catalog)
}

/// The served catalog plus the exposed-id → upstream-id table the gateway
/// decodes requests with. Claude's clients only accept ids that look like
/// Claude models, so ids are namespaced on the way out; the table is the only
/// thing that maps a picked id back, and it also marks which ids belong to the
/// catalog at all (those bypass the family and fixed forwarding rules).
pub type AliasTable = std::collections::BTreeMap<String, String>;

fn build_role_slot_catalog(roles: Vec<ClientRoleEntry>, anthropic: bool) -> (Value, AliasTable) {
    let mut aliases = AliasTable::new();
    let mut data = Vec::with_capacity(roles.len());
    // Two roles can name the same model; the menu offers it once (the
    // first role in sonnet/opus/haiku/fable order wins) while every route
    // stays resolvable, so tier traffic still reaches that model.
    let mut listed: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in roles {
        aliases.insert(entry.route.clone(), entry.upstream.clone());
        if !listed.insert(entry.upstream.clone()) {
            continue;
        }
        let (id, display_name) = if entry.supports_1m {
            (
                format!("{}[1m]", entry.route),
                format!("{} · 1M", entry.display_name),
            )
        } else {
            (entry.route.clone(), entry.display_name.clone())
        };
        data.push(json!({
            "id": id,
            "display_name": display_name,
            "description": format!("上游: {}", entry.upstream),
        }));
    }
    (finish_catalog(data, anthropic), aliases)
}

fn clean_display_name(entry: &Value, upstream: &str) -> String {
    entry["display_name"]
        .as_str()
        .or_else(|| entry["name"].as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(upstream)
        .to_string()
}

/// Build the served client catalog strictly from the provider's saved model
/// inventory (`provider_model_catalogs`).
///
/// - Never falls back to live upstream discovery: an empty saved inventory
///   yields an empty catalog (`data: []`) so every surface shows the exact same
///   saved inventory.
/// - For `claude_desktop`, assigned role slots resolve `display_name` and
///   `supports_1m` from `saved_models`.
/// - For `claude_code`, non-Anthropic IDs are namespaced as `claude-{upstream}`
///   solely to pass Claude Code's `/(claude|anthropic)/i` filter, while
///   `display_name` ALWAYS carries the clean non-prefixed label so the `/model`
///   picker never shows `claude-` prefixes. Models already assigned to the four
///   family tier env vars (`excluded_tier_models`) are omitted from `data` to
///   avoid duplicate entries, while staying registered in `aliases`.
pub fn effective_catalog_from_saved_models(
    mapping: Option<&str>,
    kind: &str,
    saved_models: &[ClientModel],
    excluded_tier_models: &std::collections::HashSet<String>,
) -> (Value, AliasTable) {
    let key = client_key(kind);
    let anthropic = matches!(key, "claude_code" | "claude_desktop");

    let roles = client_role_entries_with_catalog(mapping, kind, saved_models);
    if !roles.is_empty() {
        return build_role_slot_catalog(roles, anthropic);
    }

    let mut seen = std::collections::HashSet::new();
    let normalized: Vec<ClientModel> = saved_models
        .iter()
        .filter_map(|model| {
            let id = model.id.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                return None;
            }
            let display_name = model.display_name.trim();
            let reasoning_efforts = if model.supports_reasoning == Some(false) {
                None
            } else {
                normalize_reasoning_efforts(model.reasoning_efforts.clone())
            };
            let supports_reasoning = model
                .supports_reasoning
                .or_else(|| reasoning_efforts.as_ref().map(|_| true));
            Some(ClientModel {
                id: id.to_string(),
                display_name: if display_name.is_empty() {
                    id.to_string()
                } else {
                    display_name.to_string()
                },
                context_window: model.context_window.filter(|v| *v > 0),
                max_output_tokens: model.max_output_tokens.filter(|v| *v > 0),
                supports_image: model.supports_image,
                supports_reasoning,
                reasoning_efforts,
                api: normalize_model_protocol(model.api.clone()),
            })
        })
        .collect();

    if normalized.is_empty() {
        return (finish_catalog(vec![], anthropic), AliasTable::new());
    }

    if key == "claude_code" {
        let mut taken = normalized
            .iter()
            .map(|model| model.id.clone())
            .collect::<std::collections::HashSet<_>>();
        let mut aliases = AliasTable::new();
        let mut data = Vec::with_capacity(normalized.len());

        for model in normalized {
            let is_1m = model.is_1m_context();
            let upstream = model.id;
            let alias = format!("claude-{upstream}");
            let exposed = if carries_anthropic_token(&upstream) || taken.contains(&alias) {
                aliases.insert(upstream.clone(), upstream.clone());
                upstream.clone()
            } else {
                taken.insert(alias.clone());
                aliases.insert(alias.clone(), upstream.clone());
                aliases.insert(upstream.clone(), upstream.clone());
                alias
            };

            if excluded_tier_models.contains(&upstream) || excluded_tier_models.contains(&exposed) {
                continue;
            }

            let (id, display_name) = if is_1m {
                (
                    format!("{exposed}[1m]"),
                    format!("{} · 1M", model.display_name),
                )
            } else {
                (exposed, model.display_name.clone())
            };
            data.push(json!({
                "id": id,
                "display_name": display_name,
                "description": format!("上游: {}", upstream),
            }));
        }

        return (finish_catalog(data, true), aliases);
    }

    let data = normalized
        .into_iter()
        .map(|model| {
            let mut item = if anthropic {
                json!({
                    "id": model.id,
                    "display_name": model.display_name,
                })
            } else {
                json!({
                    "id": model.id,
                    "display_name": model.display_name,
                    "name": model.display_name,
                })
            };
            attach_model_metadata(&mut item, &model);
            item
        })
        .collect::<Vec<_>>();
    (finish_catalog(data, anthropic), AliasTable::new())
}

pub fn effective_catalog_ex(
    mapping: Option<&str>,
    kind: &str,
    provider: Option<&Value>,
) -> Result<(Value, AliasTable), String> {
    let anthropic = matches!(client_key(kind), "claude_code" | "claude_desktop");
    // Role slots replace the raw catalog for Claude's clients. They are the
    // ids those clients fully support, and building them needs no provider
    // call — a provider whose model-list endpoint is unavailable still gets a
    // usable menu.
    let roles = client_role_entries(mapping, kind);
    if !roles.is_empty() {
        return Ok(build_role_slot_catalog(roles, anthropic));
    }
    let mode = catalog_mode(mapping, kind);
    let custom = client_models(mapping, kind);
    if mode == "custom" && custom.is_empty() {
        return Err("自定义模型列表至少需要一个模型".to_string());
    }
    let mut data = if mode == "custom" {
        vec![]
    } else {
        provider
            .and_then(|catalog| catalog["data"].as_array())
            .cloned()
            .ok_or_else(|| "供应商模型目录不可用，无法生成有效列表".to_string())?
    };
    for entry in &mut data {
        if let Some(id) = entry["id"].as_str().map(str::trim).map(str::to_string) {
            entry["id"] = Value::String(id);
        }
    }
    let custom_ids = custom
        .iter()
        .map(|model| model.id.clone())
        .collect::<Vec<_>>();
    let one_m_by_id = custom
        .iter()
        .filter(|model| model.is_1m_context())
        .map(|model| model.id.clone())
        .collect::<std::collections::HashSet<_>>();
    if mode != "provider" {
        for model in custom {
            if let Some(entry) = data
                .iter_mut()
                .find(|entry| entry["id"].as_str() == Some(model.id.as_str()))
            {
                entry["display_name"] = json!(model.display_name);
            } else {
                data.push(json!({"id":model.id,"display_name":model.display_name}));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    data.retain(|entry| {
        entry["id"]
            .as_str()
            .is_some_and(|id| !id.trim().is_empty() && seen.insert(id.to_string()))
    });
    if data.is_empty() {
        return Err("有效模型目录为空".to_string());
    }

    // Namespacing is Claude Code only: it is the client that filters ids down
    // to `claude`/`anthropic`, and it can only be served through discovery.
    let namespacing = client_key(kind) == "claude_code";
    let mut aliases = AliasTable::new();
    if namespacing {
        let mut taken = data
            .iter()
            .filter_map(|entry| entry["id"].as_str().map(str::to_string))
            .collect::<std::collections::HashSet<_>>();
        let configured = custom_ids
            .iter()
            .map(String::as_str)
            .collect::<std::collections::HashSet<_>>();
        for entry in &mut data {
            let Some(upstream) = entry["id"].as_str().map(str::to_string) else {
                continue;
            };
            let display = clean_display_name(entry, &upstream);
            entry["display_name"] = Value::String(display);
            let alias = format!("claude-{upstream}");
            if carries_anthropic_token(&upstream) || taken.contains(&alias) {
                // Already recognizable, or an alias would collide with a real
                // catalog id: leave it alone rather than guess later.
                aliases.insert(upstream.clone(), upstream);
                continue;
            }
            taken.insert(alias.clone());
            aliases.insert(alias.clone(), upstream.clone());
            // A model the catalog itself carries — the list the tier variables
            // and the person's choices come from — passes through under its own
            // name too, so the family and fixed rules cannot hijack it.
            if configured.contains(upstream.as_str()) {
                aliases.insert(upstream.clone(), upstream.clone());
            }
            entry["id"] = Value::String(alias);
        }
        let mut expanded = Vec::with_capacity(data.len());
        for entry in data {
            let Some(exposed) = entry["id"].as_str().map(str::to_string) else {
                continue;
            };
            let upstream = aliases.get(&exposed).cloned().unwrap_or_default();
            let one_m = one_m_by_id.contains(&upstream)
                || extract_model_capacities(&entry)
                    .0
                    .is_some_and(|ctx| ctx >= ONE_M_CONTEXT_THRESHOLD);
            let mut entry = entry;
            // A model that supports 1M is offered as the 1M entry only: two
            // rows for one model would just be a 200K twin nobody wants.
            if one_m {
                let display = entry["display_name"]
                    .as_str()
                    .unwrap_or(&upstream)
                    .to_string();
                entry["id"] = json!(format!("{exposed}[1m]"));
                entry["display_name"] = json!(format!("{display} · 1M"));
            }
            expanded.push(entry);
        }
        data = expanded;
    }

    Ok((finish_catalog(data, anthropic), aliases))
}

fn finish_catalog(mut data: Vec<Value>, anthropic: bool) -> Value {
    for entry in &mut data {
        if let Some(object) = entry.as_object_mut() {
            if anthropic {
                object.insert("type".into(), json!("model"));
                object
                    .entry("created_at")
                    .or_insert(json!("1970-01-01T00:00:00Z"));
            } else {
                object.entry("object").or_insert(json!("model"));
                object.entry("created").or_insert(json!(0));
                object.entry("owned_by").or_insert(json!("cc-use"));
            }
        }
    }
    if anthropic {
        json!({"first_id":data.first().and_then(|entry| entry.get("id")),"last_id":data.last().and_then(|entry| entry.get("id")),"data":data,"has_more":false})
    } else {
        json!({"object":"list","data":data})
    }
}

/// The settings key an alias table lives under, scoped to one key and client.
pub fn alias_table_key(api_key_id: &str, kind: &str) -> String {
    format!("model-alias-map.{}.{}", api_key_id, client_key(kind))
}

/// The settings key an alias table lives under when scoped to a ClientProfile,
/// ensuring multiple profiles referencing the same API key never collide.
pub fn alias_table_key_for_profile(profile_id: &str) -> String {
    format!("model-alias-map.profile.{}", profile_id)
}

/// Extract a single client's v2-formatted mapping JSON from a legacy/v2 multi-client mapping.
pub fn extract_single_client_mapping(mapping: Option<&str>, kind: &str) -> Option<String> {
    let raw = mapping?.trim();
    if raw.is_empty() {
        return None;
    }
    let Ok(mut value) = serde_json::from_str::<Value>(raw) else {
        return None;
    };
    remove_retired_rules(&mut value);
    let key = client_key(kind);
    if value["version"] == 2 {
        let scope = value["clients"].get(key)?;
        if !scope.is_object() {
            return None;
        }
        return Some(json!({ "version": 2, "clients": { key: scope } }).to_string());
    }
    // Legacy v1 flat mapping
    let upstream = upstream_mapping(raw, key)
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({"mode": "follow"}));
    let mut scope = serde_json::Map::new();
    if key == "grok" {
        if let Some(model) = value
            .get("grok")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            scope.insert("model".to_string(), json!(model));
        }
    } else {
        scope.insert("catalog".to_string(), json!({"mode": "provider"}));
    }
    scope.insert("upstream".to_string(), upstream);
    Some(json!({ "version": 2, "clients": { key: Value::Object(scope) } }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_supports1m_deserializes_to_1m_context_window_and_omits_legacy_field() {
        let legacy = r#"{"id":"claude-opus-4-6","displayName":"Opus","supports1m":true}"#;
        let model: ClientModel = serde_json::from_str(legacy).unwrap();
        assert_eq!(model.context_window, Some(ONE_M_CONTEXT_THRESHOLD));
        assert!(model.is_1m_context());

        let serialized = serde_json::to_value(&model).unwrap();
        assert!(serialized.get("supports1m").is_none());
        assert_eq!(serialized["contextWindow"], ONE_M_CONTEXT_THRESHOLD);

        let with_explicit_ctx = r#"{"id":"gemini-pro","displayName":"Gemini","supports1m":true,"contextWindow":1048576}"#;
        let model2: ClientModel = serde_json::from_str(with_explicit_ctx).unwrap();
        assert_eq!(model2.context_window, Some(1_048_576));
    }

    #[test]
    fn extract_metadata_distinguishes_image_explicitly_and_ignores_attachment() {
        let pdf_only = json!({
            "id": "mistral-large",
            "attachment": true,
            "modalities": { "input": ["text", "pdf"], "output": ["text"] }
        });
        let meta = extract_model_metadata(&pdf_only);
        assert_eq!(meta.supports_image, Some(false));

        let vision = json!({
            "id": "gpt-5",
            "limit": { "context": 400000, "output": 128000 },
            "modalities": { "input": ["text", "image"] },
            "reasoning": true,
            "reasoning_options": [
                { "type": "toggle" },
                { "type": "effort", "values": ["low", "medium", "high", "unknown_tier"] }
            ]
        });
        let meta2 = extract_model_metadata(&vision);
        assert_eq!(meta2.context_window, Some(400_000));
        assert_eq!(meta2.max_output_tokens, Some(128_000));
        assert_eq!(meta2.supports_image, Some(true));
        assert_eq!(meta2.supports_reasoning, Some(true));
        assert_eq!(
            meta2.reasoning_efforts,
            Some(vec!["low".into(), "medium".into(), "high".into()])
        );

        let bare = json!({ "id": "plain-model" });
        let meta3 = extract_model_metadata(&bare);
        assert_eq!(meta3.supports_image, None);
        assert_eq!(meta3.supports_reasoning, None);
        assert_eq!(meta3.reasoning_efforts, None);
    }

    #[test]
    fn attach_model_metadata_emits_capacities_modalities_and_reasoning_levels() {
        let model = ClientModel {
            id: "claude-opus-4-6".into(),
            display_name: "Opus".into(),
            context_window: Some(1_000_000),
            max_output_tokens: Some(128_000),
            supports_image: Some(true),
            supports_reasoning: Some(true),
            reasoning_efforts: Some(vec!["low".into(), "high".into(), "max".into()]),
            api: Some("anthropic-messages".into()),
        };
        let mut item = json!({ "id": "claude-opus-4-6" });
        attach_model_metadata(&mut item, &model);
        assert_eq!(item["context_window"], 1_000_000);
        assert_eq!(item["max_output_tokens"], 128_000);
        assert_eq!(item["input_modalities"], json!(["text", "image"]));
        assert_eq!(item["reasoning"], true);
        assert_eq!(item["api"], "anthropic-messages");
        assert_eq!(item["supported_endpoint_types"], json!(["anthropic"]));
        assert_eq!(
            item["supported_reasoning_levels"],
            json!([
                { "effort": "low", "description": "low reasoning effort" },
                { "effort": "high", "description": "high reasoning effort" },
                { "effort": "max", "description": "max reasoning effort" }
            ])
        );
    }

    #[test]
    fn extract_model_metadata_maps_supported_endpoint_types_when_api_missing() {
        let newapi_entry = json!({
            "id": "claude-sonnet-4-6",
            "supported_endpoint_types": ["openai", "anthropic"]
        });
        let meta = extract_model_metadata(&newapi_entry);
        assert_eq!(meta.api.as_deref(), Some("anthropic-messages"));

        let gemini_entry = json!({
            "id": "gemini-2.5-pro",
            "supportedEndpoints": ["gemini"]
        });
        let meta2 = extract_model_metadata(&gemini_entry);
        assert_eq!(meta2.api.as_deref(), Some("google-generative-ai"));
    }
}
