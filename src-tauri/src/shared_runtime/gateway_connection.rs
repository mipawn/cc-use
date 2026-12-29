//! The effective upstream connection a gateway outlet uses.
//!
//! A gateway binds one API key and adds its own connection settings on top of
//! the provider: an optional Base URL, an explicit authentication scheme and an
//! optional User-Agent. Model discovery, HTTP, SSE and the WebSocket handshake
//! all resolve through this module so they cannot disagree about which address,
//! credential, header set or User-Agent the upstream sees.
//!
//! Everything here is pure: the caller reads the provider, key and gateway row
//! out of the database and passes them in. Nothing in this module opens a
//! connection or imports `tauri`, so the daemon, the CLI and the app share the
//! same rules.

use crate::models::{ApiKey, GatewayConnectionConfig, Provider};
use crate::shared_runtime::{request_headers, user_agent};
use axum::http::header::{HeaderMap, HeaderName, HeaderValue, USER_AGENT};

/// Deliberately does not repeat the rejected value: it is a URL a person typed
/// and an error travels further than a log line.
pub const INVALID_BASE_URL: &str =
    "Gateway Base URL must be an absolute http(s) URL with a host and without credentials, query or fragment";
pub const INVALID_AUTH_SCHEME: &str =
    "Gateway authentication scheme must be auto, bearer, x-api-key, x-goog-api-key or none";
pub const INVALID_STORED_CONFIG: &str = "The stored gateway connection configuration is invalid";

/// Authentication explicitly chosen by the gateway. Never guessed from the
/// model, the path or a client-typed API key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayAuthScheme {
    Auto,
    Bearer,
    XApiKey,
    XGoogApiKey,
    None,
}

impl GatewayAuthScheme {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "bearer" => Some(Self::Bearer),
            "x-api-key" => Some(Self::XApiKey),
            "x-goog-api-key" => Some(Self::XGoogApiKey),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Bearer => "bearer",
            Self::XApiKey => "x-api-key",
            Self::XGoogApiKey => "x-goog-api-key",
            Self::None => "none",
        }
    }
}

/// Everything the request path needs from a gateway row once resolved.
///
/// Contains the bound key's credential, so it is intentionally not `Debug` and
/// is never serialized to the UI.
#[derive(Clone)]
pub struct GatewayConnection {
    pub effective_base_url: String,
    pub auth_scheme: GatewayAuthScheme,
    pub user_agent_override: Option<String>,
    pub strict_model_catalog: bool,
    /// The bound key's value; never logged or serialized.
    api_key_value: String,
    pub http_proxy: Option<String>,
}

/// Which traffic the header policy is being built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayTraffic {
    /// A request forwarded on behalf of an external client.
    Forward,
    /// An active catalogue query: there is no inbound User-Agent to prefer.
    ModelDiscovery,
    /// A WebSocket upgrade handshake; preserves inbound `Origin` for upstreams
    /// that validate it.
    WebSocket,
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Validate and normalize a caller-supplied connection configuration.
///
/// Empty strings become "not overridden". An invalid URL or User-Agent is
/// refused here, where the editor can show the field-level error; the stored
/// provider address is only validated when the connection is actually used.
pub fn normalize_config(
    config: Option<&GatewayConnectionConfig>,
) -> Result<GatewayConnectionConfig, String> {
    let base_url = match normalize_optional(config.and_then(|value| value.base_url.as_deref())) {
        Some(base_url) => Some(validate_base_url(&base_url)?),
        None => None,
    };
    let auth_scheme = match config
        .map(|value| value.auth_scheme.trim())
        .unwrap_or("auto")
    {
        "" => GatewayAuthScheme::Auto,
        raw => GatewayAuthScheme::parse(raw).ok_or_else(|| INVALID_AUTH_SCHEME.to_string())?,
    };
    let user_agent = user_agent::validate(config.and_then(|value| value.user_agent.as_deref()))?;
    let strict_model_catalog = config.is_some_and(|value| value.strict_model_catalog);
    Ok(GatewayConnectionConfig {
        base_url,
        auth_scheme: auth_scheme.as_str().to_string(),
        user_agent,
        strict_model_catalog,
    })
}

/// Effective connection for a gateway row: gateway override else provider
/// address, explicit gateway auth scheme, optional UA override.
pub fn resolve(
    provider: &Provider,
    api_key: &ApiKey,
    config: Option<&GatewayConnectionConfig>,
) -> Result<GatewayConnection, String> {
    let config = normalize_config(config)?;
    let raw_base_url = config
        .base_url
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(provider.base_url.as_str());
    let effective_base_url = validate_base_url(raw_base_url)?;
    let auth_scheme = GatewayAuthScheme::parse(&config.auth_scheme)
        .ok_or_else(|| INVALID_AUTH_SCHEME.to_string())?;
    Ok(GatewayConnection {
        effective_base_url,
        auth_scheme,
        user_agent_override: config.user_agent,
        strict_model_catalog: config.strict_model_catalog,
        api_key_value: api_key.value.clone(),
        http_proxy: provider
            .http_proxy
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
    })
}

/// Read the connection configuration stored in `gateway_connection_config`.
///
/// A real SQL `NULL` is the legacy default; a non-NULL value that is not a
/// well-formed object with an explicit `authScheme` is corrupt and reported
/// (without echoing the stored text) instead of silently downgraded.
pub fn config_from_json(raw: Option<&str>) -> Result<Option<GatewayConnectionConfig>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.trim().is_empty() {
        return Err(INVALID_STORED_CONFIG.to_string());
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Stored {
        #[serde(default)]
        base_url: Option<String>,
        #[serde(default)]
        auth_scheme: Option<String>,
        #[serde(default)]
        user_agent: Option<String>,
        #[serde(default)]
        strict_model_catalog: bool,
    }
    let stored: Stored =
        serde_json::from_str(raw).map_err(|_| INVALID_STORED_CONFIG.to_string())?;
    let auth_scheme = stored
        .auth_scheme
        .as_deref()
        .and_then(GatewayAuthScheme::parse)
        .ok_or_else(|| INVALID_STORED_CONFIG.to_string())?;
    Ok(Some(GatewayConnectionConfig {
        // Historical URL/User-Agent strings are kept for repair; they are
        // only validated when used or explicitly re-saved.
        base_url: normalize_optional(stored.base_url.as_deref()),
        auth_scheme: auth_scheme.as_str().to_string(),
        user_agent: normalize_optional(stored.user_agent.as_deref()),
        strict_model_catalog: stored.strict_model_catalog,
    }))
}

pub fn config_to_json(config: &GatewayConnectionConfig) -> Result<String, String> {
    serde_json::to_string(config).map_err(|_| INVALID_STORED_CONFIG.to_string())
}

/// Validate an absolute http(s) upstream Base URL and return it without a
/// trailing slash. Path prefixes (and IPv6 literals) are allowed; embedded
/// credentials, queries and fragments are not.
pub fn validate_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(INVALID_BASE_URL.to_string());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| INVALID_BASE_URL.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(INVALID_BASE_URL.to_string());
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(INVALID_BASE_URL.to_string());
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(INVALID_BASE_URL.to_string());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// Join a request path onto the effective Base URL, merging a single `/v1`.
///
/// The gateway is reached at its own root (`/chat/completions`, `/models`),
/// while the provider address may already carry a prefix and `/v1`
/// (`/relay/v1`). The client's query string is preserved verbatim.
pub fn join_upstream_path(base_url: &str, request_path: &str) -> Result<String, String> {
    let base_url = validate_base_url(base_url)?;
    let (path, query) = request_path
        .split_once('?')
        .map_or((request_path, None), |(path, query)| (path, Some(query)));
    let mut parsed = url::Url::parse(&base_url).map_err(|_| INVALID_BASE_URL.to_string())?;
    let mut base_path = parsed.path().trim_end_matches('/').to_string();
    let client_path = path.trim_start_matches('/');
    let base_has_v1 = base_path == "/v1" || base_path.ends_with("/v1");

    let gemini_client_ver = ["v1beta", "v1alpha"]
        .into_iter()
        .find(|ver| client_path == *ver || client_path.starts_with(&format!("{ver}/")));

    let is_bare_gemini_inference = client_path.starts_with("models/")
        && client_path.rsplit_once(':').is_some_and(|(model, action)| {
            !model.strip_prefix("models/").unwrap_or("").is_empty()
                && !model.strip_prefix("models/").unwrap_or("").contains('/')
                && matches!(
                    action,
                    "generateContent" | "streamGenerateContent" | "countTokens"
                )
        });

    let relative = if let Some(ver) = gemini_client_ver {
        if base_has_v1 {
            base_path = base_path
                .strip_suffix("/v1")
                .unwrap_or(&base_path)
                .to_string();
        }
        let ver_suffix = format!("/{ver}");
        if base_path == ver_suffix || base_path.ends_with(&ver_suffix) {
            client_path
                .strip_prefix(ver)
                .map(str::to_string)
                .unwrap_or_default()
        } else {
            format!("/{client_path}")
        }
    } else if is_bare_gemini_inference {
        let base_has_gemini_ver = base_path == "/v1beta"
            || base_path.ends_with("/v1beta")
            || base_path == "/v1alpha"
            || base_path.ends_with("/v1alpha");
        if base_has_gemini_ver {
            format!("/{client_path}")
        } else {
            if base_has_v1 {
                base_path = base_path
                    .strip_suffix("/v1")
                    .unwrap_or(&base_path)
                    .to_string();
            }
            format!("/v1beta/{client_path}")
        }
    } else {
        let client_has_v1 = client_path == "v1" || client_path.starts_with("v1/");
        if client_has_v1 {
            if base_has_v1 {
                // Both carry /v1: keep exactly one.
                client_path
                    .strip_prefix("v1")
                    .map(str::to_string)
                    .unwrap_or_default()
            } else {
                format!("/{client_path}")
            }
        } else if base_has_v1 {
            format!("/{client_path}")
        } else {
            format!("/v1/{client_path}")
        }
    };

    let full_path = if relative.is_empty() {
        if base_path.is_empty() {
            "/".to_string()
        } else {
            base_path
        }
    } else if base_path.is_empty() {
        relative
    } else {
        format!("{base_path}{relative}")
    };
    parsed.set_path(&full_path);
    parsed.set_query(query.filter(|value| !value.is_empty()));
    Ok(parsed.to_string())
}

/// Remove hop-by-hop headers, including every field the `Connection` header
/// names dynamically. Shared by the HTTP forwarding path, the WebSocket
/// handshake and the gateway header policy.
pub fn strip_hop_by_hop_headers(headers: &mut HeaderMap) {
    let connection_headers = headers
        .get_all("connection")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .filter_map(|value| value.parse::<HeaderName>().ok())
        .collect::<Vec<_>>();

    for name in connection_headers {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
}

/// Inbound headers a gateway request never forwards as-is. The bound key's
/// credential replaces the local session token, and framing headers are
/// regenerated for the upstream request.
const PROTECTED_HEADERS: &[&str] = &[
    "authorization",
    "x-api-key",
    "x-goog-api-key",
    "proxy-authorization",
    "host",
    "content-length",
    "accept-encoding",
    "connection",
    "upgrade",
    "keep-alive",
    "te",
    "trailer",
    "transfer-encoding",
    "proxy-authenticate",
];

/// Provider header rules must not smuggle any of these: authentication,
/// framing or WebSocket handshake fields are generated by the proxy itself.
fn provider_rule_is_reserved(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    PROTECTED_HEADERS.contains(&name.as_str())
        || name == "content-encoding"
        || name.starts_with("sec-websocket-")
}

/// Browser-originated context and CORS preflight headers that must not leak
/// upstream on HTTP gateway traffic (e.g. `Origin: chrome-extension://...`
/// triggers Bilibili's OpenResty 412 block). Deliberately excluded from
/// `provider_rule_is_reserved` so explicit provider `requestHeaders` still win.
const BROWSER_CONTEXT_HEADERS: &[&str] = &[
    "origin",
    "referer",
    "cookie",
    "access-control-request-method",
    "access-control-request-headers",
    "access-control-request-private-network",
];

fn is_browser_context_header_prefix(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("sec-fetch-") || lower.starts_with("sec-ch-ua")
}

/// Remove inbound browser context headers (`Origin`, `Referer`, `Cookie`,
/// `Sec-Fetch-*`, `Sec-Ch-Ua*`, `Access-Control-Request-*`).
pub fn strip_browser_context_headers(headers: &mut HeaderMap) {
    for name in BROWSER_CONTEXT_HEADERS {
        headers.remove(*name);
    }
    let prefixed: Vec<HeaderName> = headers
        .keys()
        .filter(|name| is_browser_context_header_prefix(name.as_str()))
        .cloned()
        .collect();
    for name in prefixed {
        headers.remove(name);
    }
}

/// Build the complete outbound header set for a gateway request.
///
/// Order: filter the inbound request's protected/hop-by-hop headers → merge the
/// provider's additive headers (using the effective Base URL for
/// `{{baseUrl}}`) → apply the gateway's explicit authentication → apply the
/// final User-Agent (`gateway.userAgent > inbound UA > provider UA`; the app
/// default only fills an active catalogue query that has no inbound UA).
pub fn build_headers(
    inbound: Option<&HeaderMap>,
    provider: &Provider,
    connection: &GatewayConnection,
    traffic: GatewayTraffic,
    fallback_user_agent: Option<&str>,
) -> Result<HeaderMap, String> {
    build_headers_with_style(
        inbound,
        provider,
        connection,
        traffic,
        fallback_user_agent,
        None,
    )
}

pub fn build_headers_with_style(
    inbound: Option<&HeaderMap>,
    provider: &Provider,
    connection: &GatewayConnection,
    traffic: GatewayTraffic,
    fallback_user_agent: Option<&str>,
    inbound_style: Option<crate::shared_runtime::InboundAuthStyle>,
) -> Result<HeaderMap, String> {
    let mut headers = inbound.cloned().unwrap_or_default();
    strip_hop_by_hop_headers(&mut headers);
    for name in PROTECTED_HEADERS {
        headers.remove(*name);
    }
    if traffic != GatewayTraffic::WebSocket {
        strip_browser_context_headers(&mut headers);
    }

    for (name, value) in request_headers::parse(provider.request_headers.as_deref()) {
        if provider_rule_is_reserved(&name) {
            continue;
        }
        let Ok(header_name) = name.parse::<HeaderName>() else {
            continue;
        };
        if headers.contains_key(&header_name) {
            continue;
        }
        let resolved = request_headers::resolve(&value, &connection.effective_base_url);
        if let Ok(header_value) = HeaderValue::from_str(&resolved) {
            headers.insert(header_name, header_value);
        }
    }

    apply_auth(
        &mut headers,
        &connection.api_key_value,
        connection.auth_scheme,
        inbound_style,
    )?;

    if let Some(override_agent) = connection.user_agent_override.as_deref() {
        let value = user_agent::parse(Some(override_agent))?.ok_or_else(|| {
            "User-Agent contains characters that cannot be sent in an HTTP header".to_string()
        })?;
        headers.insert(USER_AGENT, value);
    } else if traffic == GatewayTraffic::ModelDiscovery && !headers.contains_key(USER_AGENT) {
        if let Some(fallback) = fallback_user_agent {
            if let Ok(value) = HeaderValue::from_str(fallback) {
                headers.insert(USER_AGENT, value);
            }
        }
    }

    Ok(headers)
}

fn apply_auth(
    headers: &mut HeaderMap,
    key_value: &str,
    scheme: GatewayAuthScheme,
    inbound_style: Option<crate::shared_runtime::InboundAuthStyle>,
) -> Result<(), String> {
    use crate::shared_runtime::InboundAuthStyle;

    let effective = match scheme {
        GatewayAuthScheme::Auto => match inbound_style {
            Some(InboundAuthStyle::XApiKey) => GatewayAuthScheme::XApiKey,
            Some(InboundAuthStyle::XGoogApiKey | InboundAuthStyle::QueryKey) => {
                GatewayAuthScheme::XGoogApiKey
            }
            Some(InboundAuthStyle::Bearer) | None => GatewayAuthScheme::Bearer,
        },
        other => other,
    };

    match effective {
        GatewayAuthScheme::Auto => unreachable!("resolved above"),
        GatewayAuthScheme::Bearer => {
            let value = HeaderValue::from_str(&format!("Bearer {key_value}"))
                .map_err(|_| "API key contains invalid characters".to_string())?;
            headers.insert("authorization", value);
            headers.remove("x-api-key");
            headers.remove("x-goog-api-key");
        }
        GatewayAuthScheme::XApiKey => {
            let value = HeaderValue::from_str(key_value)
                .map_err(|_| "API key contains invalid characters".to_string())?;
            headers.insert("x-api-key", value);
            headers.remove("authorization");
            headers.remove("x-goog-api-key");
        }
        GatewayAuthScheme::XGoogApiKey => {
            let value = HeaderValue::from_str(key_value)
                .map_err(|_| "API key contains invalid characters".to_string())?;
            headers.insert("x-goog-api-key", value);
            headers.remove("authorization");
            headers.remove("x-api-key");
        }
        GatewayAuthScheme::None => {
            headers.remove("authorization");
            headers.remove("x-api-key");
            headers.remove("x-goog-api-key");
        }
    }
    Ok(())
}

/// Flatten a header map into name/value pairs for clients that build their own
/// request (reqwest, tokio-tungstenite). Duplicate values are preserved.
pub fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_string(), value.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn provider(base_url: &str) -> Provider {
        Provider {
            query_config: None,
            request_headers: None,
            wallet_balance_script: None,
            id: "provider-1".to_string(),
            name: "Provider".to_string(),
            base_url: base_url.to_string(),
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

    fn api_key(value: &str) -> ApiKey {
        ApiKey {
            query_config: None,
            usage_script: None,
            id: "key-1".to_string(),
            provider_id: "provider-1".to_string(),
            alias: None,
            value: value.to_string(),
            types: vec!["claude_code".to_string()],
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
            access_token: None,
            account_user_id: None,
            custom_usage_script: None,
        }
    }

    fn config(base_url: Option<&str>, scheme: &str, ua: Option<&str>) -> GatewayConnectionConfig {
        GatewayConnectionConfig {
            base_url: base_url.map(str::to_string),
            auth_scheme: scheme.to_string(),
            user_agent: ua.map(str::to_string),
            strict_model_catalog: false,
        }
    }

    #[test]
    fn gateway_override_wins_over_the_provider_address() {
        let provider = provider("https://provider.example.com");
        let key = api_key("sk-real");
        let resolved = resolve(
            &provider,
            &key,
            Some(&config(
                Some("https://gateway.example.com/relay"),
                "x-api-key",
                None,
            )),
        )
        .expect("resolve");
        assert_eq!(
            resolved.effective_base_url,
            "https://gateway.example.com/relay"
        );
        assert_eq!(resolved.auth_scheme, GatewayAuthScheme::XApiKey);
        assert!(resolved.user_agent_override.is_none());
    }

    #[test]
    fn empty_override_falls_back_to_the_provider_address() {
        let provider = provider("https://provider.example.com/v1");
        let key = api_key("sk-real");
        let resolved = resolve(
            &provider,
            &key,
            Some(&config(Some("  "), "bearer", Some(""))),
        )
        .expect("resolve");
        assert_eq!(
            resolved.effective_base_url,
            "https://provider.example.com/v1"
        );
        assert_eq!(resolved.auth_scheme, GatewayAuthScheme::Bearer);
        assert!(resolved.user_agent_override.is_none());
    }

    #[test]
    fn location_credentials_and_queries_are_rejected_without_echoing_the_url() {
        for raw in [
            "ftp://example.com",
            "https://user:secret@example.com",
            "https://example.com/v1?token=secret",
            "https://example.com/v1#frag",
            "not a url",
            "https://",
        ] {
            let error = validate_base_url(raw).unwrap_err();
            assert!(
                !error.contains("secret"),
                "error must not echo the URL: {error}"
            );
        }
    }

    #[test]
    fn path_joining_merges_a_single_v1() {
        let cases = [
            (
                "https://example.com",
                "/models",
                "https://example.com/v1/models",
            ),
            (
                "https://example.com/",
                "/v1/models",
                "https://example.com/v1/models",
            ),
            (
                "https://example.com/v1",
                "/responses",
                "https://example.com/v1/responses",
            ),
            (
                "https://example.com/v1",
                "/v1/responses",
                "https://example.com/v1/responses",
            ),
            (
                "https://example.com/relay",
                "/chat/completions",
                "https://example.com/relay/v1/chat/completions",
            ),
            (
                "https://example.com/relay/v1",
                "/v1/chat/completions?x=1",
                "https://example.com/relay/v1/chat/completions?x=1",
            ),
            (
                "http://[::1]:8080/v1",
                "/models",
                "http://[::1]:8080/v1/models",
            ),
        ];
        for (base, path, expected) in cases {
            assert_eq!(
                join_upstream_path(base, path).expect("join"),
                expected,
                "base={base} path={path}"
            );
        }
    }

    #[test]
    fn auth_application_keeps_only_one_credential_header() {
        let provider = provider("https://example.com");
        let mut inbound = HeaderMap::new();
        inbound.insert(
            "authorization",
            HeaderValue::from_static("Bearer session-local"),
        );
        inbound.insert("x-api-key", HeaderValue::from_static("sk-inbound"));

        let bearer = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &bearer,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer sk-real")
        );
        assert!(headers.get("x-api-key").is_none());

        let x_api_key = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::XApiKey,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &x_api_key,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get("x-api-key").and_then(|v| v.to_str().ok()),
            Some("sk-real")
        );
        assert!(headers.get("authorization").is_none());

        let none = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::None,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &none,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert!(headers.get("authorization").is_none());
        assert!(headers.get("x-api-key").is_none());
    }

    #[test]
    fn user_agent_priority_gateway_then_inbound_then_provider_then_default() {
        let mut provider = provider("https://example.com");
        provider.request_headers = Some(r#"{"User-Agent":"provider-agent/1.0"}"#.to_string());

        let with_override = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: Some("gateway-agent/9".to_string()),
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let mut inbound = HeaderMap::new();
        inbound.insert(USER_AGENT, HeaderValue::from_static("client-agent/2"));
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &with_override,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
            Some("gateway-agent/9")
        );

        let no_override = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &no_override,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
            Some("client-agent/2")
        );

        let headers = build_headers(
            None,
            &provider,
            &no_override,
            GatewayTraffic::ModelDiscovery,
            Some("cc-use/3.x"),
        )
        .unwrap();
        assert_eq!(
            headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
            Some("provider-agent/1.0"),
            "provider UA fills an active discovery with no inbound value"
        );

        provider.request_headers = None;
        let headers = build_headers(
            None,
            &provider,
            &no_override,
            GatewayTraffic::ModelDiscovery,
            Some("cc-use/3.x"),
        )
        .unwrap();
        assert_eq!(
            headers.get(USER_AGENT).and_then(|v| v.to_str().ok()),
            Some("cc-use/3.x")
        );

        // Plain forwarding never forces the app's catalogue User-Agent.
        let headers =
            build_headers(None, &provider, &no_override, GatewayTraffic::Forward, None).unwrap();
        assert!(headers.get(USER_AGENT).is_none());
    }

    #[test]
    fn provider_headers_are_additive_and_replace_the_base_url_template() {
        let mut provider = provider("https://provider.example.com/v1");
        provider.request_headers = Some(
            r#"{"X-Relay":"origin={{baseUrl}}","Authorization":"Bearer provider-secret","Upgrade":"h2c","Sec-WebSocket-Key":"injected"}"#
                .to_string(),
        );
        let connection = GatewayConnection {
            effective_base_url: "https://gateway.example.com/relay".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let mut inbound = HeaderMap::new();
        inbound.insert("x-relay", HeaderValue::from_static("client-value"));
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &connection,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get("x-relay").and_then(|v| v.to_str().ok()),
            Some("client-value"),
            "inbound value wins over the provider rule"
        );
        assert_eq!(
            headers.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer sk-real")
        );
        assert!(headers.get("upgrade").is_none());
        assert!(headers.get("sec-websocket-key").is_none());
    }

    #[test]
    fn connection_declared_hop_by_hop_headers_are_dropped() {
        let provider = provider("https://example.com");
        let connection = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::None,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let mut inbound = HeaderMap::new();
        inbound.insert("connection", HeaderValue::from_static("x-hop, keep-alive"));
        inbound.insert("x-hop", HeaderValue::from_static("drop-me"));
        inbound.insert("connection-keep", HeaderValue::from_static("keep-me"));
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &connection,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert!(headers.get("x-hop").is_none());
        assert!(headers.get("connection").is_none());
    }

    #[test]
    fn stored_config_reads_back_and_rejects_corrupt_json_safely() {
        let parsed = config_from_json(Some(
            r#"{"baseUrl":"https://gateway.example.com","authScheme":"x-api-key","userAgent":"agent/1"}"#,
        ))
        .unwrap()
        .expect("stored config");
        assert_eq!(
            parsed.base_url.as_deref(),
            Some("https://gateway.example.com")
        );
        assert_eq!(parsed.auth_scheme, "x-api-key");
        assert_eq!(parsed.user_agent.as_deref(), Some("agent/1"));

        assert!(config_from_json(None).unwrap().is_none());
        let error = config_from_json(Some(r#"{"baseUrl":"SECRET-RAW"#)).unwrap_err();
        assert!(
            !error.contains("SECRET-RAW"),
            "error must not echo raw JSON"
        );
        let error = config_from_json(Some(r#"{"baseUrl":"x"}"#)).unwrap_err();
        assert!(error.contains("invalid"));
    }

    #[test]
    fn draft_config_validation_accepts_defaults_and_rejects_bad_fields() {
        let defaults = normalize_config(None).unwrap();
        assert_eq!(defaults.auth_scheme, "auto");
        assert!(defaults.base_url.is_none());

        let normalized = normalize_config(Some(&config(
            Some("  https://example.com/relay/  "),
            "X-API-KEY",
            Some("  agent/1  "),
        )))
        .unwrap();
        assert_eq!(
            normalized.base_url.as_deref(),
            Some("https://example.com/relay")
        );
        assert_eq!(normalized.auth_scheme, "x-api-key");
        assert_eq!(normalized.user_agent.as_deref(), Some("agent/1"));

        assert_eq!(
            normalize_config(Some(&config(None, "x-goog-api-key", None)))
                .unwrap()
                .auth_scheme,
            "x-goog-api-key"
        );
        assert!(normalize_config(Some(&config(Some("nope"), "bearer", None))).is_err());
        assert!(normalize_config(Some(&config(None, "basic", None))).is_err());
        let ua_error =
            normalize_config(Some(&config(None, "bearer", Some("bad\nagent")))).unwrap_err();
        assert!(
            !ua_error.contains("bad"),
            "error must not echo the User-Agent"
        );
    }

    #[test]
    fn stored_json_round_trips_through_the_dto() {
        let raw = config_to_json(&GatewayConnectionConfig {
            base_url: Some("https://gateway.example.com".to_string()),
            auth_scheme: "bearer".to_string(),
            user_agent: None,
            strict_model_catalog: false,
        })
        .unwrap();
        assert_eq!(
            raw,
            r#"{"baseUrl":"https://gateway.example.com","authScheme":"bearer","userAgent":null}"#
        );
        let parsed = config_from_json(Some(&raw)).unwrap().expect("config");
        assert_eq!(parsed.auth_scheme, "bearer");
        assert!(!parsed.strict_model_catalog);
    }

    #[test]
    fn api_keys_that_cannot_travel_are_rejected_without_echoing_them() {
        let provider = provider("https://example.com");
        let connection = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real\r\nx-injected: 1".to_string(),
            http_proxy: None,
        };
        let error =
            build_headers(None, &provider, &connection, GatewayTraffic::Forward, None).unwrap_err();
        assert!(!error.contains("injected"));
    }

    #[test]
    fn auto_auth_mirrors_inbound_style_and_strips_protected_headers() {
        let provider = provider("https://example.com");
        let connection = GatewayConnection {
            effective_base_url: "https://example.com".to_string(),
            auth_scheme: GatewayAuthScheme::Auto,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-upstream".to_string(),
            http_proxy: None,
        };

        let mut inbound_x_api = HeaderMap::new();
        inbound_x_api.insert("x-api-key", HeaderValue::from_static("session-claude"));
        let out_claude = build_headers_with_style(
            Some(&inbound_x_api),
            &provider,
            &connection,
            GatewayTraffic::Forward,
            None,
            Some(crate::shared_runtime::InboundAuthStyle::XApiKey),
        )
        .unwrap();
        assert_eq!(
            out_claude.get("x-api-key").and_then(|v| v.to_str().ok()),
            Some("sk-upstream")
        );
        assert!(out_claude.get("authorization").is_none());
        assert!(out_claude.get("x-goog-api-key").is_none());

        let mut inbound_goog = HeaderMap::new();
        inbound_goog.insert("x-goog-api-key", HeaderValue::from_static("session-gem"));
        let out_gem = build_headers_with_style(
            Some(&inbound_goog),
            &provider,
            &connection,
            GatewayTraffic::Forward,
            None,
            Some(crate::shared_runtime::InboundAuthStyle::QueryKey),
        )
        .unwrap();
        assert_eq!(
            out_gem.get("x-goog-api-key").and_then(|v| v.to_str().ok()),
            Some("sk-upstream")
        );
        assert!(out_gem.get("authorization").is_none());
        assert!(out_gem.get("x-api-key").is_none());

        let out_bearer = build_headers_with_style(
            None,
            &provider,
            &connection,
            GatewayTraffic::Forward,
            None,
            Some(crate::shared_runtime::InboundAuthStyle::Bearer),
        )
        .unwrap();
        assert_eq!(
            out_bearer
                .get("authorization")
                .and_then(|v| v.to_str().ok()),
            Some("Bearer sk-upstream")
        );
    }

    #[test]
    fn join_upstream_path_handles_gemini_v1beta_and_v1_base_urls() {
        assert_eq!(
            join_upstream_path(
                "https://relay.example.com/v1",
                "/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
            )
            .unwrap(),
            "https://relay.example.com/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            join_upstream_path(
                "https://generativelanguage.googleapis.com/v1beta",
                "/v1beta/models/gemini-2.5-pro:generateContent"
            )
            .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:generateContent"
        );
        assert_eq!(
            join_upstream_path(
                "https://relay.example.com/proxy/v1",
                "/models/gemini-2.5-pro:generateContent"
            )
            .unwrap(),
            "https://relay.example.com/proxy/v1beta/models/gemini-2.5-pro:generateContent"
        );
    }

    #[test]
    fn http_gateway_traffic_strips_browser_context_headers() {
        let provider = provider("https://index-translate.bilibili.com/v1");
        let connection = GatewayConnection {
            effective_base_url: "https://index-translate.bilibili.com/v1".to_string(),
            auth_scheme: GatewayAuthScheme::None,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "not-needed".to_string(),
            http_proxy: None,
        };
        let mut inbound = HeaderMap::new();
        inbound.insert(
            "origin",
            HeaderValue::from_static("chrome-extension://abcdefghijklmnop"),
        );
        inbound.insert("referer", HeaderValue::from_static("https://example.com/"));
        inbound.insert("cookie", HeaderValue::from_static("sid=secret"));
        inbound.insert("sec-fetch-mode", HeaderValue::from_static("cors"));
        inbound.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        inbound.insert("sec-fetch-dest", HeaderValue::from_static("empty"));
        inbound.insert(
            "sec-ch-ua",
            HeaderValue::from_static("\"Chromium\";v=\"131\""),
        );
        inbound.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
        inbound.insert(
            "access-control-request-method",
            HeaderValue::from_static("POST"),
        );
        inbound.insert(
            "access-control-request-headers",
            HeaderValue::from_static("content-type"),
        );
        inbound.insert(
            "access-control-request-private-network",
            HeaderValue::from_static("true"),
        );
        inbound.insert("content-type", HeaderValue::from_static("application/json"));

        for traffic in [GatewayTraffic::Forward, GatewayTraffic::ModelDiscovery] {
            let headers =
                build_headers(Some(&inbound), &provider, &connection, traffic, None).unwrap();
            for dropped in [
                "origin",
                "referer",
                "cookie",
                "sec-fetch-mode",
                "sec-fetch-site",
                "sec-fetch-dest",
                "sec-ch-ua",
                "sec-ch-ua-mobile",
                "access-control-request-method",
                "access-control-request-headers",
                "access-control-request-private-network",
            ] {
                assert!(
                    headers.get(dropped).is_none(),
                    "expected {dropped} to be stripped for {traffic:?}"
                );
            }
            assert_eq!(
                headers.get("content-type").and_then(|v| v.to_str().ok()),
                Some("application/json")
            );
        }
    }

    #[test]
    fn explicit_provider_origin_and_referer_rules_still_apply() {
        let mut provider = provider("https://relay.example.com/v1");
        provider.request_headers = Some(
            r#"{"Origin":"https://allowed.example.com","Referer":"https://allowed.example.com/app"}"#
                .to_string(),
        );
        let connection = GatewayConnection {
            effective_base_url: "https://relay.example.com/v1".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let mut inbound = HeaderMap::new();
        inbound.insert(
            "origin",
            HeaderValue::from_static("chrome-extension://abcdefghijklmnop"),
        );
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &connection,
            GatewayTraffic::Forward,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get("origin").and_then(|v| v.to_str().ok()),
            Some("https://allowed.example.com")
        );
        assert_eq!(
            headers.get("referer").and_then(|v| v.to_str().ok()),
            Some("https://allowed.example.com/app")
        );
    }

    #[test]
    fn websocket_gateway_traffic_preserves_inbound_origin() {
        let provider = provider("https://gateway.example.com/v1");
        let connection = GatewayConnection {
            effective_base_url: "https://gateway.example.com/v1".to_string(),
            auth_scheme: GatewayAuthScheme::Bearer,
            user_agent_override: None,
            strict_model_catalog: false,
            api_key_value: "sk-real".to_string(),
            http_proxy: None,
        };
        let mut inbound = HeaderMap::new();
        inbound.insert("origin", HeaderValue::from_static("https://desktop.local"));
        let headers = build_headers(
            Some(&inbound),
            &provider,
            &connection,
            GatewayTraffic::WebSocket,
            None,
        )
        .unwrap();
        assert_eq!(
            headers.get("origin").and_then(|v| v.to_str().ok()),
            Some("https://desktop.local")
        );
    }
}
