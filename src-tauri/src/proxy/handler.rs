use crate::db::Database;
use crate::models::{ApiKey, ClientProfile, Provider, ProxySession, RequestLog};
use crate::proxy::console::ConsoleEvent;
use crate::proxy::{rectifier, usage_parser};
use crate::proxy::{ProxyState, RequestPermits};
use crate::shared_runtime::gateway_connection::{self, GatewayConnection, GatewayTraffic};
use crate::shared_runtime::gateway_model_policy;
use crate::shared_runtime::{
    classify_request_auth_with_style, decide_route_plan, infer_upstream_family_from_path,
    strip_query_param, user_agent, InboundAuthStyle, RequestAuth, RoutePlan, UpstreamFamily,
};

use axum::{
    body::Body,
    extract::ws::{
        CloseFrame as AxumCloseFrame, Message as WsMessage, WebSocket, WebSocketUpgrade,
    },
    extract::State as AxumState,
    extract::{ConnectInfo, FromRequestParts},
    http::{HeaderMap, HeaderValue, Request, Response, StatusCode},
    response::IntoResponse,
};
use futures::{SinkExt, Stream, StreamExt};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

const MAX_REQUEST_BODY_BYTES: usize = 50 * 1024 * 1024;
const MAX_NON_STREAM_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const MAX_DECOMPRESSED_CAPTURE_BYTES: usize = 64 * 1024 * 1024;
const MAX_COMPRESSED_STREAM_CAPTURE_BYTES: usize = 16 * 1024 * 1024;
const MAX_STREAM_DETAIL_CAPTURE_BYTES: usize = 256 * 1024;
const MAX_SSE_MODEL_NORMALIZATION_LINE_BYTES: usize = 1024 * 1024;
const MAX_WS_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;
const MAX_WS_WRITE_BUFFER_BYTES: usize = MAX_WS_MESSAGE_BYTES + 128 * 1024;
const WS_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

struct RouteExecution {
    upstream_url: String,
    real_api_key: Option<String>,
    api_key: Option<ApiKey>,
    client_profile: Option<ClientProfile>,
    model_mapping: Option<String>,
    auth_scheme: Option<UpstreamAuthScheme>,
    log_ctx: Option<ResolvedSessionContext>,
    provider: Option<Provider>,
    cli_type: Option<String>,
    /// The User-Agent this key sends upstream, when one was chosen. `None`
    /// leaves the client's own value alone.
    user_agent: Option<String>,
    /// Exposed catalog id → provider model id, for the session's client kind.
    aliases: std::collections::BTreeMap<String, String>,
    /// Gateway outlets forward the body unchanged; model mapping must not
    /// rewrite the client's model.
    transparent: bool,
    /// Resolved gateway connection. One instance is used by model discovery,
    /// HTTP/SSE forwarding and the WebSocket handshake.
    gateway: Option<GatewayConnection>,
    /// Inbound credential transport style for Gateway `auto` auth mirroring.
    inbound_style: Option<InboundAuthStyle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpstreamAuthScheme {
    XApiKey,
    Bearer,
    None,
}

#[derive(Clone)]
struct ResolvedSessionContext {
    session_token: String,
    provider_id: String,
    api_key_id: String,
    project_id: Option<String>,
    // Snapshot names
    key_alias: Option<String>,
    provider_name: Option<String>,
    project_name: Option<String>,
}

/// Bundles everything each exit point needs to emit a `ConsoleEvent`.
/// Grouped so handler / build_route_execution / resolve_session_resources
/// can share the same reject / upstream_error / ok emitters without dragging
/// 4 extra parameters through every helper signature.
struct EmitCtx<'a> {
    state: &'a ProxyState,
    request_id: &'a str,
    method: &'a str,
    path: &'a str,
    start_time: std::time::Instant,
    /// Filled in once the request has been parsed. Events emitted before that
    /// (a rejection, say) carry no model rather than a guess.
    model: Option<String>,
    request_kind: Option<String>,
}

impl<'a> EmitCtx<'a> {
    fn elapsed_ms(&self) -> u64 {
        self.start_time.elapsed().as_millis() as u64
    }

    fn reject(&self, reason: &str) {
        self.state.emit_console(
            ConsoleEvent::rejected(
                self.request_id,
                self.method,
                self.path,
                self.elapsed_ms(),
                reason,
            )
            .with_routing(self.model.as_deref(), self.request_kind.as_deref()),
        );
    }

    /// A local answer stood in for the upstream's rejection.
    fn estimated(
        &self,
        upstream: &str,
        provider: Option<&str>,
        key_alias: Option<&str>,
        detail: &str,
    ) {
        self.state.emit_console(
            ConsoleEvent::estimated(
                self.request_id,
                self.method,
                self.path,
                200,
                self.elapsed_ms(),
                upstream,
                provider,
                key_alias,
                detail,
            )
            .with_routing(self.model.as_deref(), self.request_kind.as_deref()),
        );
    }

    fn upstream_error(
        &self,
        upstream: &str,
        provider: Option<&str>,
        key_alias: Option<&str>,
        error: &str,
    ) {
        self.state.emit_console(
            ConsoleEvent::upstream_error(
                self.request_id,
                self.method,
                self.path,
                self.elapsed_ms(),
                upstream,
                provider,
                key_alias,
                error,
            )
            .with_routing(self.model.as_deref(), self.request_kind.as_deref()),
        );
    }

    /// An upstream response with a non-2xx status, keeping the status visible.
    fn upstream_response_error(
        &self,
        status: u16,
        upstream: &str,
        provider: Option<&str>,
        key_alias: Option<&str>,
        error: &str,
    ) {
        self.state.emit_console(
            ConsoleEvent::upstream_response_error(
                self.request_id,
                self.method,
                self.path,
                status,
                self.elapsed_ms(),
                upstream,
                provider,
                key_alias,
                error,
            )
            .with_routing(self.model.as_deref(), self.request_kind.as_deref()),
        );
    }

    fn ws_upgraded(&self, upstream: &str, provider: Option<&str>, key_alias: Option<&str>) {
        self.state.emit_console(
            ConsoleEvent::ws_upgraded(
                self.request_id,
                self.path,
                self.elapsed_ms(),
                upstream,
                provider,
                key_alias,
            )
            .with_routing(self.model.as_deref(), self.request_kind.as_deref()),
        );
    }

    fn pending(
        &self,
        upstream: &str,
        provider: Option<&str>,
        key_alias: Option<&str>,
        is_streaming: bool,
        request_headers: Option<Vec<String>>,
        request_body: Option<String>,
    ) {
        let mut evt = ConsoleEvent::pending(
            self.request_id,
            self.method,
            self.path,
            upstream,
            provider,
            key_alias,
            is_streaming,
        );
        if let ConsoleEvent::Request {
            request_headers: ref mut target_headers,
            request_body: ref mut target_body,
            ..
        } = evt
        {
            *target_headers = request_headers;
            *target_body = request_body;
        }
        self.state
            .emit_console(evt.with_routing(self.model.as_deref(), self.request_kind.as_deref()));
    }
}

struct RequestCancellationGuard {
    state: Arc<ProxyState>,
    request_id: String,
    method: String,
    path: String,
    upstream_url: String,
    provider_name: Option<String>,
    key_alias: Option<String>,
    start_time: std::time::Instant,
    status: Option<u16>,
    /// Filled in once the route is resolved; lets a client abort write the
    /// same request_logs row a transport failure would.
    log_ctx: Option<LogContext>,
    armed: bool,
}

impl RequestCancellationGuard {
    fn new(
        state: Arc<ProxyState>,
        request_id: &str,
        method: &str,
        path: &str,
        upstream_url: &str,
        provider_name: Option<String>,
        key_alias: Option<String>,
        start_time: std::time::Instant,
    ) -> Self {
        Self {
            state,
            request_id: request_id.to_string(),
            method: method.to_string(),
            path: path.to_string(),
            upstream_url: upstream_url.to_string(),
            provider_name,
            key_alias,
            start_time,
            status: None,
            log_ctx: None,
            armed: true,
        }
    }

    fn set_status(&mut self, status: u16) {
        self.status = Some(status);
    }

    fn set_log_ctx(&mut self, log_ctx: Option<LogContext>) {
        self.log_ctx = log_ctx;
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RequestCancellationGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(mut ctx) = self.log_ctx.clone() {
            ctx.status_code = self.status;
            record_usage(
                &ctx,
                &usage_parser::TokenUsage::default(),
                None,
                false,
                RequestOutcome::TransportError,
                Some("Client disconnected before response".to_string()),
            );
        }
        self.state.emit_console(ConsoleEvent::cancelled(
            &self.request_id,
            &self.method,
            &self.path,
            self.status,
            self.start_time.elapsed().as_millis() as u64,
            &self.upstream_url,
            self.provider_name.as_deref(),
            self.key_alias.as_deref(),
        ));
    }
}

const DEFAULT_CORS_ALLOW_HEADERS: &str = "authorization, content-type, x-api-key, x-goog-api-key, anthropic-version, anthropic-beta, x-session-id";
const CORS_ALLOW_METHODS: &str = "GET, POST, PUT, PATCH, DELETE, OPTIONS";
const CORS_MAX_AGE_SECS: &str = "600";

struct CorsRequestMeta {
    is_preflight: bool,
    request_headers: Option<String>,
    request_private_network: bool,
}

fn extract_cors_meta(req: &Request<Body>) -> Option<CorsRequestMeta> {
    let origin = req
        .headers()
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let _ = origin;
    let is_preflight = req.method() == axum::http::Method::OPTIONS
        && req.headers().contains_key("access-control-request-method");
    let request_headers = req
        .headers()
        .get("access-control-request-headers")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let request_private_network = req
        .headers()
        .get("access-control-request-private-network")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"));
    Some(CorsRequestMeta {
        is_preflight,
        request_headers,
        request_private_network,
    })
}

fn build_cors_preflight_response(meta: &CorsRequestMeta) -> Response<Body> {
    let allow_headers = meta
        .request_headers
        .as_deref()
        .and_then(|value| HeaderValue::from_str(value).ok())
        .unwrap_or_else(|| HeaderValue::from_static(DEFAULT_CORS_ALLOW_HEADERS));
    let mut response = Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header("access-control-allow-origin", "*")
        .header("access-control-allow-methods", CORS_ALLOW_METHODS)
        .header("access-control-allow-headers", allow_headers)
        .header("access-control-max-age", CORS_MAX_AGE_SECS)
        .header(
            "vary",
            "Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
        );
    if meta.request_private_network {
        response = response.header("access-control-allow-private-network", "true");
    }
    response
        .body(Body::empty())
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn apply_cors_response_headers(response: &mut Response<Body>, meta: &CorsRequestMeta) {
    if response.status() == StatusCode::SWITCHING_PROTOCOLS {
        return;
    }
    let headers = response.headers_mut();
    for name in [
        "access-control-allow-origin",
        "access-control-allow-credentials",
        "access-control-expose-headers",
        "access-control-allow-private-network",
    ] {
        headers.remove(name);
    }
    headers.insert("access-control-allow-origin", HeaderValue::from_static("*"));
    headers.insert(
        "access-control-expose-headers",
        HeaderValue::from_static("*"),
    );
    if meta.request_private_network {
        headers.insert(
            "access-control-allow-private-network",
            HeaderValue::from_static("true"),
        );
    }
    let has_vary_origin = headers
        .get_all("vary")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("origin"));
    if !has_vary_origin {
        headers.append("vary", HeaderValue::from_static("Origin"));
    }
}

/// Main proxy handler — forwards HTTP requests and WebSocket connections to the upstream provider.
///
/// Handles browser CORS preflight and response headers exclusively on the proxy
/// path; daemon management routes (`/_management/*`) never pass through here.
pub async fn proxy_handler(
    state: AxumState<Arc<ProxyState>>,
    req: Request<Body>,
) -> Result<Response<Body>, Response<Body>> {
    let cors_meta = extract_cors_meta(&req);
    if let Some(meta) = cors_meta.as_ref().filter(|meta| meta.is_preflight) {
        return Ok(build_cors_preflight_response(meta));
    }
    let mut result = proxy_handler_inner(state, req).await;
    if let Some(meta) = cors_meta.as_ref() {
        match &mut result {
            Ok(response) | Err(response) => apply_cors_response_headers(response, meta),
        }
    }
    result
}

async fn proxy_handler_inner(
    AxumState(state): AxumState<Arc<ProxyState>>,
    req: Request<Body>,
) -> Result<Response<Body>, Response<Body>> {
    state
        .request_count
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let start_time = std::time::Instant::now();
    let request_id = nanoid::nanoid!();

    let method_str = req.method().as_str().to_string();

    let auth_header = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let x_api_key = req
        .headers()
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let x_goog_api_key = req
        .headers()
        .get("x-goog-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let req_query = req.uri().query().map(str::to_string);
    let req_path = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let logged_req_path = strip_query_param(&req_path, "key");
    // NB: path-based family inference only matters for PassThrough (i.e.
    // when we're forwarding to official anthropic/openai on the user's
    // behalf). Session-routed requests carry their provider via the
    // session token, so we must not reject them here just because the
    // CLI uses the vanilla `/v1/messages` path (without any /claude or
    // /openai/v1 prefix). Defer the inference to the PassThrough branch.
    let (request_auth, inbound_style) = classify_request_auth_with_style(
        if auth_header.is_empty() {
            None
        } else {
            Some(auth_header)
        },
        if x_api_key.is_empty() {
            None
        } else {
            Some(x_api_key)
        },
        if x_goog_api_key.is_empty() {
            None
        } else {
            Some(x_goog_api_key)
        },
        req_query.as_deref(),
    );

    let mut emit = EmitCtx {
        state: &state,
        request_id: &request_id,
        method: &method_str,
        path: &logged_req_path,
        start_time,
        model: None,
        request_kind: None,
    };

    // R8 LAN guard: when the daemon is explicitly bound to the LAN, a peer that
    // is not loopback may only use the local gateway/session tokens. A
    // provider credential would be forwarded with this machine's real upstream
    // keys, turning the proxy into an open relay, so it is rejected here before
    // routing. Loopback peers keep every existing behaviour, and a missing
    // `ConnectInfo` (in-process router tests / direct handler calls) is treated
    // as the trusted local case — the production listener always installs it.
    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|connect_info| connect_info.0.ip());
    if let Some(peer_ip) = peer_ip {
        if !peer_ip.is_loopback() && matches!(&request_auth, RequestAuth::ProviderCredential) {
            let reason = "Provider credentials are not accepted from non-loopback peers; use a gateway or session token";
            emit.reject(reason);
            return Err(error_response(StatusCode::FORBIDDEN, reason));
        }
    }

    let request_permits = match state.try_acquire_request_permits(match &request_auth {
        RequestAuth::SessionToken(token) => Some(token.as_str()),
        _ => None,
    }) {
        Ok(permits) => permits,
        Err(reason) => {
            emit.reject(reason);
            return Err(error_response(StatusCode::TOO_MANY_REQUESTS, reason));
        }
    };

    let mut req = req;
    let mut coexist_session_override: Option<String> = None;
    let mut effective_req_path = req_path.clone();
    let mut pre_read_body: Option<axum::body::Bytes> = None;

    if let Some(codex_rest) = strip_codex_backend_prefix(&req_path).map(str::to_string) {
        if peer_ip.is_some_and(|ip| !ip.is_loopback()) {
            let reason = "Codex coexistence router is only accessible from loopback";
            emit.reject(reason);
            return Err(error_response(StatusCode::FORBIDDEN, reason));
        }
        let is_codex_ws = req
            .headers()
            .get("upgrade")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
        if is_codex_ws {
            // Codex 0.179+ treats HTTP 426 on Responses WebSocket upgrade as a
            // permanent per-session fallback to HTTP POST `/responses`.
            emit.reject("WebSocket disabled for Codex coexistence router");
            return Err(error_response(
                StatusCode::UPGRADE_REQUIRED,
                "WebSocket disabled for Codex coexistence router; fall back to HTTP",
            ));
        }

        let (mut parts, body) = req.into_parts();
        let mut body_bytes = match axum::body::to_bytes(body, MAX_REQUEST_BODY_BYTES).await {
            Ok(b) => b,
            Err(_) => {
                emit.reject("Failed to read request body");
                return Err(error_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Request body exceeds local size limit or could not be read",
                ));
            }
        };

        let codex_rest_path = codex_rest.split('?').next().unwrap_or(&codex_rest);
        let is_responses_post = parts.method == axum::http::Method::POST
            && matches!(codex_rest_path, "/responses" | "/responses/compact");

        let custom_route_match = if is_responses_post {
            let model_name = serde_json::from_slice::<serde_json::Value>(&body_bytes)
                .ok()
                .and_then(|v| {
                    v.get("model")
                        .and_then(|m| m.as_str())
                        .map(|s| s.trim().to_string())
                })
                .filter(|s| !s.is_empty());
            if let Some(model) = model_name {
                emit.model = Some(model.clone());
                match state.db.lock() {
                    Ok(db) => {
                        let token = db
                            .settings_get_value(
                                crate::shared_runtime::CODEX_SESSION_TOKEN_SETTING_KEY,
                            )
                            .ok()
                            .flatten()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        token.and_then(|tok| {
                            resolve_codex_coexist_custom_model(&db, &tok, &model)
                                .map(|resolved| (tok, model, resolved))
                        })
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some((session_token, requested_model, resolved_client_model)) = custom_route_match {
            // Strictly isolate ChatGPT / OpenAI identity headers before routing
            // to a third-party provider in coexist mode.
            strip_chatgpt_identity_headers(&mut parts.headers);
            if resolved_client_model != requested_model {
                body_bytes = rewrite_request_model(body_bytes, Some(&resolved_client_model));
            }
            coexist_session_override = Some(session_token);
            effective_req_path = format!("/v1{}", codex_rest);
            pre_read_body = Some(body_bytes);
            req = Request::from_parts(parts, Body::empty());
        } else {
            return forward_codex_official_passthrough(
                &state,
                &request_id,
                parts.method,
                &codex_rest,
                &logged_req_path,
                parts.headers,
                body_bytes,
                start_time,
                request_permits,
            )
            .await;
        }
    }

    let route_execution = {
        let db = match state.db.lock() {
            Ok(db) => db,
            Err(_) => {
                emit.reject("Database lock failed");
                return Err(error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Database lock failed",
                ));
            }
        };
        let route_plan = if let Some(session_token) = coexist_session_override {
            RoutePlan::ExplicitSession { session_token }
        } else {
            route_plan_with_codex_takeover_fallback(&db, &effective_req_path, &request_auth)
        };
        match build_route_execution(&db, &effective_req_path, route_plan, inbound_style, &emit) {
            Ok(re) => re,
            Err(resp) => return Err(resp),
        }
    };

    let req_path = effective_req_path;

    // Gateway model discovery strictly serves the provider's saved model
    // catalog (`provider_model_catalogs`) so every gateway and client sees the
    // exact inventory maintained on the provider (empty if nothing was saved).
    if route_execution.transparent
        && req.method() == axum::http::Method::GET
        && is_model_discovery_path(req.uri().path())
    {
        if let Some(provider) = &route_execution.provider {
            let key_alias = route_execution
                .api_key
                .as_ref()
                .and_then(|key| key.alias.as_deref());
            let (saved, saved_pref) = match state
                .db
                .lock()
                .map_err(|_| "Database lock failed".to_string())
                .and_then(|db| {
                    let catalog = db.provider_model_catalog_get(&provider.id)?;
                    let pref =
                        crate::services::models_dev::get_provider_preference(&db, &provider.id)
                            .ok()
                            .flatten();
                    Ok((catalog, pref))
                }) {
                Ok(pair) => pair,
                Err(error) => {
                    emit.upstream_error(
                        &route_execution.upstream_url,
                        Some(provider.name.as_str()),
                        key_alias,
                        &error,
                    );
                    return Err(error_response(StatusCode::INTERNAL_SERVER_ERROR, &error));
                }
            };
            let models = if let Some(index) = crate::services::models_dev::cached_index_sync() {
                let preferred = crate::services::models_dev::resolve_provider_id(
                    &index,
                    provider,
                    saved_pref.as_deref(),
                );
                crate::services::models_dev::enrich_client_models(
                    saved.models,
                    &index,
                    preferred.as_deref(),
                )
            } else {
                saved.models
            };
            let is_gemini_discovery =
                gateway_model_policy::is_gemini_discovery_path(req.uri().path())
                    || matches!(
                        route_execution.inbound_style,
                        Some(InboundAuthStyle::XGoogApiKey | InboundAuthStyle::QueryKey)
                    );
            let body_json = if is_gemini_discovery {
                let gemini_models = models
                    .iter()
                    .map(|model| {
                        let name = if model.display_name.trim().is_empty() {
                            model.id.as_str()
                        } else {
                            model.display_name.as_str()
                        };
                        let mut entry = serde_json::json!({
                            "name": format!("models/{}", model.id),
                            "displayName": name,
                            "supportedGenerationMethods": ["generateContent"],
                        });
                        if let Some(ctx) = model.context_window {
                            entry["inputTokenLimit"] = serde_json::json!(ctx);
                        }
                        if let Some(out) = model.max_output_tokens {
                            entry["outputTokenLimit"] = serde_json::json!(out);
                        }
                        entry
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({"models": gemini_models})
            } else {
                let data = models
                    .iter()
                    .map(|model| {
                        let name = if model.display_name.trim().is_empty() {
                            model.id.as_str()
                        } else {
                            model.display_name.as_str()
                        };
                        let mut entry = serde_json::json!({
                            "id": model.id,
                            "object": "model",
                            "created": 0,
                            "display_name": name,
                            "name": name,
                            "owned_by": "gateway"
                        });
                        crate::shared_runtime::model_mapping::attach_model_metadata(
                            &mut entry, model,
                        );
                        entry
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({"object":"list","data":data})
            };
            state.emit_console(ConsoleEvent::ok(
                &request_id,
                &method_str,
                &logged_req_path,
                200,
                start_time.elapsed().as_millis() as u64,
                &route_execution.upstream_url,
                Some(provider.name.as_str()),
                key_alias,
                false,
            ));
            return Ok(axum::Json(body_json).into_response());
        }
    }

    // Gateways optionally enforce the bound provider's saved model catalog
    // when strict_model_catalog is enabled; by default inference requests
    // pass through while /v1/models discovery still follows the provider catalog.
    let strict_catalog = route_execution
        .gateway
        .as_ref()
        .is_some_and(|g| g.strict_model_catalog);
    let gateway_allowed_models: Option<Vec<String>> = if route_execution.transparent {
        if strict_catalog {
            let allowed = if let Some(provider) = route_execution.provider.as_ref() {
                match state
                    .db
                    .lock()
                    .map_err(|_| "Database lock failed".to_string())
                    .and_then(|db| db.provider_model_catalog_get(&provider.id))
                {
                    Ok(catalog) => catalog
                        .models
                        .into_iter()
                        .map(|model| model.id)
                        .collect::<Vec<_>>(),
                    Err(error) => {
                        emit.reject(&error);
                        return Err(error_response(StatusCode::INTERNAL_SERVER_ERROR, &error));
                    }
                }
            } else {
                Vec::new()
            };
            if let Err((status, reason)) = gateway_model_policy::validate_gateway_envelope(
                req.method(),
                &req_path,
                req.headers(),
                &allowed,
            ) {
                emit.reject(reason);
                return Err(error_response(status, reason));
            }
            Some(allowed)
        } else {
            if let Err((status, reason)) =
                gateway_model_policy::validate_gateway_passthrough_envelope(req.method(), &req_path)
            {
                emit.reject(reason);
                return Err(error_response(status, reason));
            }
            None
        }
    } else {
        None
    };

    // Model discovery strictly reflects the provider's saved model catalog
    // without applying inference model rewriting to directory IDs.
    if req.method() == axum::http::Method::GET && is_model_discovery_path(req.uri().path()) {
        if let (Some(provider), Some(key), Some(kind)) = (
            &route_execution.provider,
            &route_execution.api_key,
            route_execution.cli_type.as_deref(),
        ) {
            let kind = crate::shared_runtime::model_mapping::client_key(kind);
            let snapshot = match crate::services::model_catalog::effective_catalog_with_profile(
                &state.db,
                provider,
                key,
                kind,
                route_execution.client_profile.as_ref(),
                Some(req.headers()),
            )
            .await
            {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    emit.upstream_error(
                        &route_execution.upstream_url,
                        Some(&provider.name),
                        key.alias.as_deref(),
                        &error,
                    );
                    return Err(error_response(StatusCode::BAD_GATEWAY, &error));
                }
            };
            let mut response = axum::Json(snapshot.catalog).into_response();
            response.headers_mut().insert(
                "x-cc-use-model-catalog-source",
                HeaderValue::from_static("provider"),
            );
            if let Ok(time) = HeaderValue::from_str(&snapshot.fetched_at) {
                response
                    .headers_mut()
                    .insert("x-cc-use-model-catalog-fetched-at", time);
            }
            state.emit_console(ConsoleEvent::ok(
                &request_id,
                &method_str,
                &logged_req_path,
                200,
                start_time.elapsed().as_millis() as u64,
                &route_execution.upstream_url,
                Some(&provider.name),
                key.alias.as_deref(),
                false,
            ));
            return Ok(response);
        }
    }

    let is_ws_upgrade = req
        .headers()
        .get("upgrade")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("websocket"))
        .unwrap_or(false);

    if is_ws_upgrade {
        let (mut parts, _body) = req.into_parts();
        let incoming_headers = parts.headers.clone();
        let ws_upgrade: WebSocketUpgrade =
            match WebSocketUpgrade::from_request_parts(&mut parts, &state).await {
                Ok(ws) => ws,
                Err(_) => {
                    emit.reject("WebSocket upgrade failed");
                    return Err(error_response(
                        StatusCode::BAD_REQUEST,
                        "WebSocket upgrade failed",
                    ));
                }
            };
        let ws_url = to_ws_url(&route_execution.upstream_url);
        let upstream_request = match build_upstream_ws_request(
            &ws_url,
            &incoming_headers,
            &route_execution,
            &req_path,
        ) {
            Ok(request) => request,
            Err(error) => {
                emit.reject(&error);
                return Err(error_response(StatusCode::BAD_REQUEST, &error));
            }
        };
        let upstream_proxy = route_execution
            .provider
            .as_ref()
            .and_then(|provider| provider.http_proxy.as_deref());
        let (upstream, upstream_response) =
            match connect_upstream_websocket(upstream_request, upstream_proxy).await {
                Ok(connection) => connection,
                Err(error) => {
                    if let Ok(mut last_err) = state.last_error.lock() {
                        *last_err = Some(error.clone());
                    }
                    emit.upstream_error(
                        &route_execution.upstream_url,
                        route_execution
                            .log_ctx
                            .as_ref()
                            .and_then(|ctx| ctx.provider_name.as_deref()),
                        route_execution
                            .log_ctx
                            .as_ref()
                            .and_then(|ctx| ctx.key_alias.as_deref()),
                        &error,
                    );
                    return Err(error_response(StatusCode::BAD_GATEWAY, &error));
                }
            };
        let selected_protocol = upstream_response
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let ws_upgrade = ws_upgrade
            .max_message_size(MAX_WS_MESSAGE_BYTES)
            .max_frame_size(MAX_WS_FRAME_BYTES)
            .max_write_buffer_size(MAX_WS_WRITE_BUFFER_BYTES);
        let ws_upgrade = if let Some(protocol) = selected_protocol {
            ws_upgrade.protocols([protocol])
        } else {
            ws_upgrade
        };
        emit.ws_upgraded(
            &route_execution.upstream_url,
            route_execution
                .log_ctx
                .as_ref()
                .and_then(|c| c.provider_name.as_deref()),
            route_execution
                .log_ctx
                .as_ref()
                .and_then(|c| c.key_alias.as_deref()),
        );
        // ws_relay outlives the handler future; keep the pieces its terminal
        // failure event needs before route_execution is moved into it.
        let ws_state = state.clone();
        let ws_request_id = request_id.clone();
        let ws_method = method_str.clone();
        let ws_path = req_path.clone();
        let ws_upstream_url = route_execution.upstream_url.clone();
        let ws_provider_name = route_execution
            .log_ctx
            .as_ref()
            .and_then(|ctx| ctx.provider_name.clone());
        let ws_key_alias = route_execution
            .log_ctx
            .as_ref()
            .and_then(|ctx| ctx.key_alias.clone());
        let ws_start_time = start_time;
        return Ok(ws_upgrade
            .on_upgrade(move |socket| async move {
                let _request_permits = request_permits;
                if let Some(failure) =
                    ws_relay(socket, upstream, route_execution, ws_state.db.clone()).await
                {
                    match failure {
                        WsRelayFailure::Upstream(error) => {
                            ws_state.emit_console(ConsoleEvent::upstream_error(
                                &ws_request_id,
                                &ws_method,
                                &ws_path,
                                ws_start_time.elapsed().as_millis() as u64,
                                &ws_upstream_url,
                                ws_provider_name.as_deref(),
                                ws_key_alias.as_deref(),
                                &error,
                            ));
                        }
                        WsRelayFailure::Policy => {
                            ws_state.emit_console(ConsoleEvent::rejected(
                                &ws_request_id,
                                &ws_method,
                                &ws_path,
                                ws_start_time.elapsed().as_millis() as u64,
                                "Gateway policy changed; WebSocket closed",
                            ));
                        }
                        WsRelayFailure::Client(error) => {
                            log::debug!("WebSocket client relay ended: {}", error);
                            ws_state.emit_console(ConsoleEvent::cancelled(
                                &ws_request_id,
                                &ws_method,
                                &ws_path,
                                None,
                                ws_start_time.elapsed().as_millis() as u64,
                                &ws_upstream_url,
                                ws_provider_name.as_deref(),
                                ws_key_alias.as_deref(),
                            ));
                        }
                    }
                }
            })
            .into_response());
    }

    let method = req.method().clone();
    let mut headers = req.headers().clone();

    if let (Some(provider), Some(connection)) = (
        route_execution.provider.as_ref(),
        route_execution.gateway.as_ref(),
    ) {
        // One policy for every gateway path: filter protected/hop-by-hop
        // headers, merge provider additive headers, apply the explicit gateway
        // auth, then the final User-Agent priority.
        match gateway_connection::build_headers_with_style(
            Some(&headers),
            provider,
            connection,
            GatewayTraffic::Forward,
            None,
            route_execution.inbound_style,
        ) {
            Ok(gateway_headers) => headers = gateway_headers,
            Err(error) => {
                emit.reject(&error);
                return Err(error_response(StatusCode::BAD_REQUEST, &error));
            }
        }
    } else {
        if let Err(error) = apply_upstream_auth_headers(&mut headers, &route_execution, &req_path) {
            emit.reject(error);
            return Err(error_response(StatusCode::BAD_REQUEST, error));
        }
        strip_hop_by_hop_headers(&mut headers);
    }
    headers.remove("accept-encoding");
    headers.remove("host");
    headers.remove("content-length");

    let body_bytes = match pre_read_body {
        Some(b) => b,
        None => match axum::body::to_bytes(req.into_body(), MAX_REQUEST_BODY_BYTES).await {
            Ok(b) => b,
            Err(_) => {
                emit.reject("Failed to read request body");
                return Err(error_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Request body exceeds local size limit or could not be read",
                ));
            }
        },
    };

    let req_only_path = req_path.split('?').next().unwrap_or(&req_path);
    if let Some(allowed) = gateway_allowed_models.as_deref() {
        if let Err((status, reason)) = gateway_model_policy::validate_gateway_body_for_path(
            req_only_path,
            allowed,
            &body_bytes,
        ) {
            emit.reject(reason);
            return Err(error_response(status, reason));
        }
    }

    let gemini_path_info = gateway_model_policy::parse_gemini_inference_path(req_only_path);
    let request_json = serde_json::from_slice::<serde_json::Value>(&body_bytes).ok();
    let request_model = request_json
        .as_ref()
        .and_then(|v| v.get("model").and_then(|m| m.as_str()))
        .map(|s| s.to_string())
        .or_else(|| gemini_path_info.map(|info| info.model_id.to_string()));
    let request_declares_stream = request_json
        .as_ref()
        .and_then(|v| v.get("stream"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || gemini_path_info.is_some_and(|info| info.action == "streamGenerateContent");
    let body_bytes = apply_model_mapping(body_bytes, &route_execution);
    let is_claude_messages = matches!(
        route_execution.cli_type.as_deref(),
        Some("claude" | "claude_code")
    ) && method == axum::http::Method::POST
        && req_path
            .split('?')
            .next()
            .is_some_and(|path| matches!(path, "/v1/messages" | "/claude/v1/messages"));
    // Label classifier traffic for the console and statistics. The request is
    // forwarded unchanged: model selection happens at launch time through
    // CLAUDE_CODE_AUTO_MODE_MODEL, not by rewriting the body.
    let request_kind = request_json
        .as_ref()
        .filter(|body| is_claude_messages && super::auto_mode::is_classifier(body))
        .map(|_| "auto_mode".to_string());
    if route_execution.gateway.is_none() {
        apply_provider_headers(&mut headers, &route_execution);
        // Last, and by replacement: a chosen UA is the final word on what the
        // upstream sees, so a provider default must not survive it.
        apply_chosen_user_agent(&mut headers, &route_execution, emit.request_id);
    }
    // Bridge dynamic client session headers (e.g. `x-session-id` from
    // `dsh-session-header`) to `x-opencode-session` for OpenCode Go upstreams.
    gateway_model_policy::apply_opencode_go_session_header(
        &mut headers,
        route_execution.provider.as_ref(),
        &route_execution.upstream_url,
    );
    let forwarded_request_model = serde_json::from_slice::<serde_json::Value>(&body_bytes)
        .ok()
        .and_then(|value| {
            value
                .get("model")
                .and_then(|model| model.as_str())
                .map(str::to_string)
        })
        .or_else(|| gemini_path_info.map(|info| info.model_id.to_string()));

    // From here on every event for this request can name the model and kind,
    // which is what the console list shows instead of the upstream URL.
    emit.model = forwarded_request_model
        .clone()
        .or_else(|| request_model.clone());
    emit.request_kind = request_kind.clone();

    let client = match crate::services::http_client::outbound_client_for_provider(
        route_execution.provider.as_ref(),
    ) {
        Ok(client) => client,
        Err(e) => {
            emit.reject(&e);
            return Err(error_response(StatusCode::BAD_GATEWAY, &e));
        }
    };
    let provider_snapshot = route_execution
        .log_ctx
        .as_ref()
        .and_then(|c| c.provider_name.clone());
    let key_snapshot = route_execution
        .log_ctx
        .as_ref()
        .and_then(|c| c.key_alias.clone());

    let detail_mode_at_dispatch = state.detail_mode.load(std::sync::atomic::Ordering::Relaxed);
    let request_content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let (pending_req_h, pending_req_b, _, _) =
        crate::proxy::console::build_detail_fields_with_content_type(
            &headers,
            &body_bytes,
            &hyper::HeaderMap::new(),
            &[],
            request_content_type,
            "",
            detail_mode_at_dispatch,
        );
    emit.pending(
        &route_execution.upstream_url,
        provider_snapshot.as_deref(),
        key_snapshot.as_deref(),
        request_declares_stream,
        pending_req_h,
        pending_req_b,
    );
    let mut cancellation_guard = RequestCancellationGuard::new(
        state.clone(),
        &request_id,
        &method_str,
        &logged_req_path,
        &route_execution.upstream_url,
        provider_snapshot.clone(),
        key_snapshot.clone(),
        start_time,
    );
    let base_log_ctx = route_execution.log_ctx.as_ref().map(|ctx| LogContext {
        db: state.db.clone(),
        session_token: ctx.session_token.clone(),
        provider_id: ctx.provider_id.clone(),
        api_key_id: ctx.api_key_id.clone(),
        project_id: ctx.project_id.clone(),
        request_model: request_model.clone(),
        upstream_request_model: normalize_model_name(forwarded_request_model.as_deref())
            .or_else(|| normalize_model_name(request_model.as_deref())),
        request_kind: request_kind.clone(),
        request_id: request_id.clone(),
        status_code: None,
        start_time,
        path: logged_req_path.clone(),
        response_content_type: String::new(),
        first_token_ms: None,
        last_token_ms: None,
        last_chunk_ms: None,
        key_alias: ctx.key_alias.clone(),
        provider_name: ctx.provider_name.clone(),
        project_name: ctx.project_name.clone(),
    });
    cancellation_guard.set_log_ctx(base_log_ctx.clone());

    let (upstream_resp, rectified) = match send_upstream_request(
        &client,
        &method,
        &route_execution,
        &headers,
        &body_bytes,
        &req_path,
    )
    .await
    {
        Ok(result) => result,
        Err(failure) => {
            cancellation_guard.disarm();
            let err_text = match failure {
                UpstreamSendFailure::Transport(error) => error.to_string(),
                UpstreamSendFailure::Rectifier(error) => error,
            };
            if let Ok(mut last_err) = state.last_error.lock() {
                *last_err = Some(err_text.clone());
            }
            emit.upstream_error(
                &route_execution.upstream_url,
                provider_snapshot.as_deref(),
                key_snapshot.as_deref(),
                &err_text,
            );
            if let Some(log_ctx) = base_log_ctx.as_ref() {
                record_usage(
                    log_ctx,
                    &usage_parser::TokenUsage::default(),
                    None,
                    request_declares_stream,
                    RequestOutcome::TransportError,
                    Some(truncate_bytes(&err_text, MAX_ERROR_MESSAGE_BYTES)),
                );
            }
            return Err(error_response(
                StatusCode::BAD_GATEWAY,
                &format!("Upstream error: {}", err_text),
            ));
        }
    };

    let status = upstream_resp.status;

    // Some relays have no count_tokens route at all, and Claude Desktop asks
    // for it on every turn. Answer locally with a labeled estimate instead of
    // forwarding the 404: the response header and the console event both say
    // the number was estimated.
    if is_count_tokens_path(&req_path)
        && matches!(status.as_u16(), 404 | 405 | 501)
        && request_json.is_some()
        // Gateway outlets are pure passthrough: never replace the upstream's
        // 404/405/501 with a local estimate.
        && route_execution.cli_type.is_some()
    {
        if let Some(estimate) = request_json.as_ref().and_then(estimate_input_tokens) {
            cancellation_guard.disarm();
            let detail = format!(
                "count_tokens 本地估算：{estimate}（上游不支持该接口，返回 {}）",
                status.as_u16()
            );
            emit.estimated(
                &route_execution.upstream_url,
                provider_snapshot.as_deref(),
                key_snapshot.as_deref(),
                &detail,
            );
            drop(upstream_resp);
            return Ok(Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/json")
                .header("x-cc-use-count-tokens", "estimated")
                .body(Body::from(
                    serde_json::json!({ "input_tokens": estimate }).to_string(),
                ))
                .unwrap_or_else(|_| Response::new(Body::from(r#"{"input_tokens":0}"#))));
        }
    }

    cancellation_guard.set_status(status.as_u16());
    let raw_resp_headers = upstream_resp.headers.clone();
    let mut resp_headers = raw_resp_headers.clone();
    strip_hop_by_hop_headers(&mut resp_headers);
    // 让客户端和本地控制台都能看出这一轮发生过整流重试（响应本身已是重试后的结果）。
    if rectified.is_some() {
        resp_headers.insert(
            "x-cc-use-rectified",
            HeaderValue::from_static("resource-bound-state"),
        );
    }
    let content_type = raw_resp_headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let content_encoding = raw_resp_headers
        .get("content-encoding")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if content_type
        .to_ascii_lowercase()
        .contains("text/event-stream")
    {
        let detail_capture = detail_mode_at_dispatch;
        let accumulator = usage_parser::StreamUsageAccumulator::new();
        let response_model =
            if route_execution.cli_type.as_deref() == Some("grok") && content_encoding.is_empty() {
                forwarded_request_model
                    .clone()
                    .or_else(|| request_model.clone())
            } else {
                None
            };
        let tracking_stream = UsageTrackingStream {
            inner: upstream_resp.body,
            accumulator,
            log_ctx: base_log_ctx.clone().map(|mut ctx| {
                ctx.status_code = Some(status.as_u16());
                ctx.response_content_type = content_type.clone();
                ctx
            }),
            console_ctx: Some(StreamConsoleCtx {
                state: state.clone(),
                request_id: request_id.clone(),
                method: method_str.clone(),
                path: logged_req_path.clone(),
                upstream_url: route_execution.upstream_url.clone(),
                start_time,
                status: status.as_u16(),
                provider_name: provider_snapshot.clone(),
                key_alias: key_snapshot.clone(),
                request_headers: headers.clone(),
                request_body: if detail_capture {
                    body_bytes.to_vec()
                } else {
                    Vec::new()
                },
                response_headers: resp_headers.clone(),
            }),
            finished: false,
            content_encoding: content_encoding.clone(),
            detail_capture,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: Some(request_permits),
        };
        let outgoing_stream = SseModelNormalizingStream::new(tracking_stream, response_model);

        let mut response = Response::builder().status(status.as_u16());
        for (name, value) in &resp_headers {
            if should_forward_response_header(name.as_str()) {
                if let Ok(v) = value.to_str() {
                    response = response.header(name.as_str(), v);
                }
            }
        }

        cancellation_guard.disarm();
        return Ok(response
            .body(Body::from_stream(outgoing_stream))
            .unwrap_or_else(|_| {
                Response::builder()
                    .status(500)
                    .body(Body::from("Internal error"))
                    .unwrap()
            }));
    }

    if raw_resp_headers
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .is_some_and(|length| length > MAX_NON_STREAM_RESPONSE_BYTES)
    {
        let reason = "Upstream response exceeds local size limit";
        cancellation_guard.disarm();
        emit.upstream_error(
            &route_execution.upstream_url,
            provider_snapshot.as_deref(),
            key_snapshot.as_deref(),
            reason,
        );
        if let Some(log_ctx) = base_log_ctx.as_ref() {
            let mut log_ctx = log_ctx.clone();
            log_ctx.status_code = Some(status.as_u16());
            record_usage(
                &log_ctx,
                &usage_parser::TokenUsage::default(),
                None,
                false,
                RequestOutcome::TransportError,
                Some(reason.to_string()),
            );
        }
        return Err(error_response(StatusCode::BAD_GATEWAY, reason));
    }

    let resp_bytes = match collect_response_body_limited(
        upstream_resp.body,
        MAX_NON_STREAM_RESPONSE_BYTES,
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(err_text) => {
            cancellation_guard.disarm();
            emit.upstream_error(
                &route_execution.upstream_url,
                provider_snapshot.as_deref(),
                key_snapshot.as_deref(),
                &err_text,
            );
            if let Some(log_ctx) = base_log_ctx.as_ref() {
                let mut log_ctx = log_ctx.clone();
                log_ctx.status_code = Some(status.as_u16());
                record_usage(
                    &log_ctx,
                    &usage_parser::TokenUsage::default(),
                    None,
                    false,
                    RequestOutcome::TransportError,
                    Some(truncate_bytes(&err_text, MAX_ERROR_MESSAGE_BYTES)),
                );
            }
            return Err(error_response(StatusCode::BAD_GATEWAY, &err_text));
        }
    };

    let mut decoded = match decompress_limited(
        &resp_bytes,
        &content_encoding,
        MAX_DECOMPRESSED_CAPTURE_BYTES,
    ) {
        Ok(decoded) => decoded,
        Err(error) => {
            // A response we cannot decode must not fall through to the
            // success/no-usage path and look green in the console.
            let message = format!("Failed to decode upstream response: {}", error);
            cancellation_guard.disarm();
            emit.upstream_response_error(
                status.as_u16(),
                &route_execution.upstream_url,
                provider_snapshot.as_deref(),
                key_snapshot.as_deref(),
                &message,
            );
            if let Some(log_ctx) = base_log_ctx.as_ref() {
                let mut log_ctx = log_ctx.clone();
                log_ctx.status_code = Some(status.as_u16());
                record_usage(
                    &log_ctx,
                    &usage_parser::TokenUsage::default(),
                    None,
                    false,
                    RequestOutcome::TransportError,
                    Some(truncate_bytes(&message, MAX_ERROR_MESSAGE_BYTES)),
                );
            }
            return Err(error_response(StatusCode::BAD_GATEWAY, &message));
        }
    };
    let response_model_was_added = route_execution.cli_type.as_deref() == Some("grok")
        && ensure_chat_completion_response_model(
            &mut decoded,
            forwarded_request_model
                .as_deref()
                .or(request_model.as_deref()),
        );
    let outgoing_resp_bytes = if response_model_was_added {
        decoded.clone()
    } else {
        resp_bytes
    };

    let mut outgoing_resp_headers = resp_headers.clone();
    let content_type = if request_kind.as_deref() == Some("auto_mode")
        && status.is_success()
        && super::auto_mode::is_message_response(&decoded)
    {
        outgoing_resp_headers.insert(
            "content-type",
            hyper::header::HeaderValue::from_static("application/json"),
        );
        "application/json".to_string()
    } else {
        content_type
    };
    if response_model_was_added {
        // The normalized body is decoded and re-serialized, so stale encoding
        // and length metadata must not be forwarded.
        outgoing_resp_headers.remove("content-encoding");
        outgoing_resp_headers.remove("content-length");
    }
    let response_text = String::from_utf8_lossy(&decoded);
    let (usage, model, is_streaming) =
        usage_parser::parse_usage_from_response_data(&response_text, &content_type);
    // A 200 classifier response that is not a valid Messages envelope is a
    // failure: Claude Code reports "classifier unavailable", so the console
    // must not show it as a successful request.
    let classifier_invalid = request_kind.as_deref() == Some("auto_mode")
        && status.is_success()
        && usage
            .as_ref()
            .is_none_or(|value| !has_billable_usage(value))
        && !super::auto_mode::is_message_response(&decoded);

    // v3.7.0 write policy:
    //   success + usage   → record (billable)
    //   any failure       → record (so 401/429/5xx stop being invisible)
    //   success, no usage → skip; these are non-inference calls like model
    //                       listing, and recording them would inflate request
    //                       counts without adding information.
    if route_execution.log_ctx.is_some() {
        let outcome = RequestOutcome::from_status(status.as_u16());
        let billable = usage.as_ref().filter(|u| has_billable_usage(u));

        if billable.is_some() || outcome != RequestOutcome::Success || classifier_invalid {
            let mut log_ctx = base_log_ctx
                .clone()
                .expect("resolved session has log context");
            log_ctx.status_code = Some(status.as_u16());
            log_ctx.response_content_type = content_type.clone();
            let error_message = if classifier_invalid {
                Some("Auto-mode classifier response was not a valid message".to_string())
            } else if outcome == RequestOutcome::Success {
                None
            } else {
                extract_error_message(&response_text)
            };
            let empty_usage = usage_parser::TokenUsage::default();
            record_usage(
                &log_ctx,
                billable.unwrap_or(&empty_usage),
                if response_model_was_added {
                    None
                } else {
                    model.as_deref()
                },
                is_streaming,
                if classifier_invalid {
                    RequestOutcome::UpstreamError
                } else {
                    outcome
                },
                error_message,
            );
        } else {
            log::debug!(
                "Usage not recorded: successful response carried no usage; path={}, status={}, content_type={}",
                req_path,
                status.as_u16(),
                content_type
            );
        }
    }

    let detail_mode = detail_mode_at_dispatch;
    let request_content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let (req_h, req_b, resp_h, resp_b) =
        crate::proxy::console::build_detail_fields_with_content_type(
            &headers,
            &body_bytes,
            &outgoing_resp_headers,
            &decoded,
            request_content_type,
            &content_type,
            detail_mode,
        );
    let mut evt = if status.is_success() && !classifier_invalid {
        ConsoleEvent::ok(
            &request_id,
            &method_str,
            &logged_req_path,
            status.as_u16(),
            start_time.elapsed().as_millis() as u64,
            &route_execution.upstream_url,
            provider_snapshot.as_deref(),
            key_snapshot.as_deref(),
            false,
        )
    } else {
        let message = if classifier_invalid {
            "Auto-mode classifier response was not a valid message".to_string()
        } else {
            extract_error_message(&response_text)
                .unwrap_or_else(|| format!("Upstream returned HTTP {}", status.as_u16()))
        };
        ConsoleEvent::upstream_response_error(
            &request_id,
            &method_str,
            &logged_req_path,
            status.as_u16(),
            start_time.elapsed().as_millis() as u64,
            &route_execution.upstream_url,
            provider_snapshot.as_deref(),
            key_snapshot.as_deref(),
            &message,
        )
    };
    if detail_mode {
        if let ConsoleEvent::Request {
            ref mut request_headers,
            ref mut request_body,
            ref mut response_headers,
            ref mut response_body,
            ..
        } = evt
        {
            *request_headers = req_h;
            *request_body = req_b;
            *response_headers = resp_h;
            *response_body = resp_b;
        }
    }
    cancellation_guard.disarm();
    state.emit_console(evt);

    let mut response = Response::builder().status(status.as_u16());
    for (name, value) in &outgoing_resp_headers {
        if should_forward_response_header(name.as_str()) {
            if let Ok(v) = value.to_str() {
                response = response.header(name.as_str(), v);
            }
        }
    }

    Ok(response
        .body(Body::from(outgoing_resp_bytes))
        .unwrap_or_else(|_| {
            Response::builder()
                .status(500)
                .body(Body::from("Internal error"))
                .unwrap()
        }))
}

fn route_plan_with_codex_takeover_fallback(
    db: &Database,
    req_path: &str,
    request_auth: &RequestAuth,
) -> RoutePlan {
    let route_plan = decide_route_plan(request_auth);
    if matches!(route_plan, RoutePlan::ExplicitSession { .. })
        || !is_codex_responses_request_path(req_path)
    {
        return route_plan;
    }

    let Ok(Some(session_token)) =
        db.settings_get_value(crate::shared_runtime::CODEX_SESSION_TOKEN_SETTING_KEY)
    else {
        return route_plan;
    };
    let session_token = session_token.trim();
    if session_token.is_empty() {
        return route_plan;
    }

    if db.proxy_session_get(session_token).ok().flatten().is_some() {
        RoutePlan::ExplicitSession {
            session_token: session_token.to_string(),
        }
    } else {
        route_plan
    }
}

fn build_route_execution(
    db: &Database,
    req_path: &str,
    route_plan: RoutePlan,
    inbound_style: Option<InboundAuthStyle>,
    emit: &EmitCtx,
) -> Result<RouteExecution, Response<Body>> {
    match route_plan {
        RoutePlan::ExplicitSession { session_token } => {
            let (session, provider, api_key, client_profile) =
                resolve_session_resources(db, &session_token, emit)?;
            let project_name = session
                .project_id
                .as_deref()
                .and_then(|pid| db.project_get(pid).ok().flatten())
                .map(|p| p.name);
            let mapping = client_profile
                .as_ref()
                .map(|profile| profile.model_config.clone())
                .unwrap_or_else(|| api_key.model_mapping.clone());
            // Gateway outlets are transparent: keep cli_type None so the model
            // catalog intercept, auto-mode adaptation, client compatibility check
            // and codex /v1/responses inference are all bypassed.
            let transparent = session.session_kind == "gateway";
            let cli_type = if transparent {
                None
            } else {
                effective_session_cli_type(session.cli_type.as_deref(), req_path)
            };
            // Written whenever this profile/key's catalog was last served; it maps an
            // exposed id (alias, role route) back to the provider's model id.
            let aliases = cli_type
                .as_deref()
                .and_then(|kind| {
                    if let Some(ref profile) = client_profile {
                        if let Some(raw) = db
                            .settings_get_value(
                                &crate::shared_runtime::model_mapping::alias_table_key_for_profile(
                                    &profile.id,
                                ),
                            )
                            .ok()
                            .flatten()
                        {
                            return Some(raw);
                        }
                    }
                    db.settings_get_value(&crate::shared_runtime::model_mapping::alias_table_key(
                        &api_key.id,
                        kind,
                    ))
                    .ok()
                    .flatten()
                })
                .and_then(|raw| {
                    serde_json::from_str::<std::collections::BTreeMap<String, String>>(&raw).ok()
                })
                .unwrap_or_default();
            let upstream_req_path = if cli_type.as_deref() == Some("claude_desktop") {
                strip_claude_desktop_prefix(req_path).to_string()
            } else {
                req_path.to_string()
            };

            // A gateway resolves one connection shared by every path: model
            // discovery, HTTP/SSE forwarding and the WebSocket handshake all
            // read this object, so they cannot disagree about URL, auth or UA.
            let (upstream_url, auth_scheme, user_agent, gateway) = if transparent {
                let connection = gateway_connection::resolve(
                    &provider,
                    &api_key,
                    session.connection_config.as_ref(),
                )
                .map_err(|error| {
                    emit.reject(&error);
                    error_response(StatusCode::BAD_GATEWAY, &error)
                })?;
                let sanitized_req_path = strip_query_param(&upstream_req_path, "key");
                let (path, query) = sanitized_req_path
                    .split_once('?')
                    .map_or((sanitized_req_path.as_str(), None), |(path, query)| {
                        (path, Some(query))
                    });
                let canonical =
                    gateway_model_policy::canonical_inference_path(path).unwrap_or(path);
                let gateway_request_path = query.map_or_else(
                    || canonical.to_string(),
                    |query| format!("{canonical}?{query}"),
                );
                let upstream_url = gateway_connection::join_upstream_path(
                    &connection.effective_base_url,
                    &gateway_request_path,
                )
                .map_err(|error| {
                    emit.reject(&error);
                    error_response(StatusCode::BAD_GATEWAY, &error)
                })?;
                let user_agent = connection.user_agent_override.clone();
                (upstream_url, None, user_agent, Some(connection))
            } else if let Some(ref profile) = client_profile {
                let conn = profile.connection_config.as_ref();
                let resolved_base_url = conn
                    .and_then(|c| c.base_url.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&provider.base_url);
                let auth_scheme =
                    conn.and_then(|c| c.auth_scheme.as_deref())
                        .and_then(|raw| match raw {
                            "x-api-key" => Some(UpstreamAuthScheme::XApiKey),
                            "bearer" => Some(UpstreamAuthScheme::Bearer),
                            "none" => Some(UpstreamAuthScheme::None),
                            _ => None,
                        });
                let user_agent = conn.and_then(|c| c.user_agent.clone());
                let upstream_url =
                    build_provider_upstream_url(resolved_base_url, &upstream_req_path, emit)?;
                (upstream_url, auth_scheme, user_agent, None)
            } else {
                let client_config_key = session_client_config_key(cli_type.as_deref());
                // Resolve base_url: clientConfigs[cli_type].baseUrl > provider.baseUrl
                let resolved_base_url = api_key
                    .client_configs
                    .as_ref()
                    .and_then(|configs| configs.get(client_config_key))
                    .and_then(|cfg| cfg.get("baseUrl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&provider.base_url);
                let client_config = api_key
                    .client_configs
                    .as_ref()
                    .and_then(|configs| configs.get(client_config_key));
                let user_agent = client_config
                    .and_then(|config| config.get("proxyUserAgent"))
                    .and_then(|value| value.as_str())
                    .map(str::to_string);
                let upstream_url =
                    build_provider_upstream_url(resolved_base_url, &upstream_req_path, emit)?;
                (
                    upstream_url,
                    client_config.and_then(read_auth_scheme),
                    user_agent,
                    None,
                )
            };

            Ok(RouteExecution {
                upstream_url,
                real_api_key: Some(api_key.value.clone()),
                api_key: Some(api_key.clone()),
                client_profile,
                model_mapping: mapping,
                auth_scheme,
                log_ctx: Some(ResolvedSessionContext {
                    session_token: session.session_token,
                    provider_id: session.provider_id,
                    api_key_id: session.api_key_id,
                    project_id: session.project_id,
                    key_alias: api_key.alias.clone(),
                    provider_name: Some(provider.name.clone()),
                    project_name,
                }),
                user_agent,
                provider: Some(provider),
                cli_type,
                aliases,
                transparent,
                gateway,
                inbound_style,
            })
        }
        RoutePlan::PassThrough => {
            // Only in PassThrough do we need to guess the upstream from the
            // path, because there's no session pointing at a concrete provider.
            let upstream_family = match infer_upstream_family_from_path(req_path) {
                Some(f) => f,
                None => {
                    let reason = "Unsupported proxy path";
                    emit.reject(reason);
                    return Err(error_response(StatusCode::NOT_FOUND, reason));
                }
            };
            let upstream_url = build_official_upstream_url(upstream_family, req_path);
            Ok(RouteExecution {
                upstream_url,
                real_api_key: None,
                api_key: None,
                client_profile: None,
                model_mapping: None,
                auth_scheme: None,
                log_ctx: None,
                provider: None,
                user_agent: None,
                cli_type: None,
                aliases: std::collections::BTreeMap::new(),
                transparent: false,
                gateway: None,
                inbound_style,
            })
        }
        RoutePlan::RejectMissingAuth => {
            let reason = "No authorization header";
            emit.reject(reason);
            Err(error_response(StatusCode::UNAUTHORIZED, reason))
        }
    }
}

fn effective_session_cli_type(cli_type: Option<&str>, req_path: &str) -> Option<String> {
    match cli_type {
        Some(value) if !value.trim().is_empty() => Some(value.to_string()),
        _ if is_codex_responses_request_path(req_path) => Some("codex-app".to_string()),
        _ => None,
    }
}

fn is_codex_responses_request_path(req_path: &str) -> bool {
    let path = req_path.split('?').next().unwrap_or(req_path);
    matches!(
        path.trim_end_matches('/'),
        "/v1/responses" | "/responses" | "/v1/responses/compact" | "/responses/compact"
    )
}

fn is_model_discovery_path(path: &str) -> bool {
    gateway_model_policy::is_discovery_path(path)
}

fn resolve_session_resources(
    db: &Database,
    session_token: &str,
    emit: &EmitCtx,
) -> Result<(ProxySession, Provider, ApiKey, Option<ClientProfile>), Response<Body>> {
    let session = match db.proxy_session_get(session_token) {
        Ok(Some(session)) => session,
        Ok(None) => {
            let reason = "Session not found";
            emit.reject(reason);
            return Err(error_response(StatusCode::UNAUTHORIZED, reason));
        }
        Err(error) => {
            emit.reject("Failed to read session");
            return Err(error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Failed to read session: {}", error),
            ));
        }
    };

    if session.revoked_at.is_some() {
        let reason = session
            .revoked_reason
            .as_deref()
            .map(|reason| format!("Session revoked: {}", reason))
            .unwrap_or_else(|| "Session revoked".to_string());
        emit.reject(&reason);
        return Err(error_response(StatusCode::UNAUTHORIZED, &reason));
    }

    if session
        .expires_at
        .as_deref()
        .is_some_and(session_time_has_passed)
    {
        let reason = "Session expired";
        emit.reject(reason);
        return Err(error_response(StatusCode::UNAUTHORIZED, reason));
    }

    if !session.is_active {
        let reason = if session.session_kind == "gateway" {
            "Gateway is disabled"
        } else {
            "Session is disabled"
        };
        emit.reject(reason);
        return Err(error_response(StatusCode::FORBIDDEN, reason));
    }

    if session.session_kind == "managed" {
        let instance = db
            .managed_instance_get_by_session_token(session_token)
            .map_err(|error| {
                error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Failed to read managed instance: {}", error),
                )
            })?;
        match instance {
            Some(instance)
                if matches!(instance.status.as_str(), "launching" | "running" | "stale") => {}
            Some(_) => {
                let reason = "Managed session is no longer active";
                emit.reject(reason);
                return Err(error_response(StatusCode::UNAUTHORIZED, reason));
            }
            None => {
                let reason = "Managed session has no instance";
                emit.reject(reason);
                return Err(error_response(StatusCode::UNAUTHORIZED, reason));
            }
        }
    }

    let provider = match db.provider_get(&session.provider_id) {
        Ok(provider) => provider,
        Err(error) => {
            emit.reject("Failed to read provider");
            return Err(error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Failed to read provider: {}", error),
            ));
        }
    };
    let provider = match provider {
        Some(p) => p,
        None => {
            let reason = "Provider not found";
            emit.reject(reason);
            return Err(error_response(StatusCode::NOT_FOUND, reason));
        }
    };
    if !provider.is_active {
        let reason = "Provider is disabled";
        emit.reject(reason);
        return Err(error_response(StatusCode::FORBIDDEN, reason));
    }

    let api_key = match db.api_key_get(&session.api_key_id) {
        Ok(api_key) => api_key,
        Err(error) => {
            emit.reject("Failed to read API key");
            return Err(error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Failed to read API key: {}", error),
            ));
        }
    };
    let api_key = match api_key {
        Some(k) => k,
        None => {
            let reason = "API key not found";
            emit.reject(reason);
            return Err(error_response(StatusCode::NOT_FOUND, reason));
        }
    };

    if api_key.provider_id != provider.id {
        let reason = "API key does not belong to session provider";
        emit.reject(reason);
        return Err(error_response(StatusCode::FORBIDDEN, reason));
    }
    if !api_key.is_active {
        let reason = "API key is disabled";
        emit.reject(reason);
        return Err(error_response(StatusCode::FORBIDDEN, reason));
    }
    if api_key.is_exhausted {
        let reason = "API key is marked exhausted";
        emit.reject(reason);
        return Err(error_response(StatusCode::FORBIDDEN, reason));
    }
    let client_profile = if let Some(ref profile_id) = session.client_profile_id {
        match db.client_profile_get(profile_id) {
            Ok(profile) => profile,
            Err(error) => {
                emit.reject("Failed to read client profile");
                return Err(error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Failed to read client profile: {}", error),
                ));
            }
        }
    } else {
        None
    };
    if client_profile.is_none()
        && !api_key_supports_session_client(&api_key, session.cli_type.as_deref())
    {
        let reason = "API key does not support this client";
        emit.reject(reason);
        return Err(error_response(StatusCode::FORBIDDEN, reason));
    }

    let now = chrono::Utc::now().to_rfc3339();
    if let Err(error) = db.proxy_session_touch(session_token, &now) {
        emit.reject("Failed to update session activity");
        return Err(error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Failed to update session activity: {}", error),
        ));
    }
    Ok((session, provider, api_key, client_profile))
}

fn session_time_has_passed(value: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|time| time.with_timezone(&chrono::Utc) <= chrono::Utc::now())
        .unwrap_or(true)
}

fn api_key_supports_session_client(api_key: &ApiKey, cli_type: Option<&str>) -> bool {
    let required_type = match cli_type {
        Some("codex" | "codex-app") => Some("codex"),
        Some("grok") => Some("grok"),
        Some("claude_desktop") => Some("claude_desktop"),
        Some("claude" | "claude_code") => Some("claude_code"),
        Some(_) => return false,
        None => None,
    };

    required_type.is_none_or(|required| api_key.types.iter().any(|kind| kind == required))
}

fn session_client_config_key(cli_type: Option<&str>) -> &str {
    match cli_type {
        Some("codex-app") => "codex",
        Some("claude") => "claude_code",
        Some(value) => value,
        None => "claude_code",
    }
}

fn build_provider_upstream_url(
    base_url: &str,
    req_path: &str,
    emit: &EmitCtx,
) -> Result<String, Response<Body>> {
    let parsed = match url::Url::parse(base_url) {
        Ok(p) => p,
        Err(_) => {
            let reason = "Invalid provider base URL";
            emit.reject(reason);
            return Err(error_response(StatusCode::BAD_GATEWAY, reason));
        }
    };
    let target_origin = match parsed.port() {
        Some(port) => format!(
            "{}://{}:{}",
            parsed.scheme(),
            parsed.host_str().unwrap_or(""),
            port
        ),
        None => format!("{}://{}", parsed.scheme(), parsed.host_str().unwrap_or("")),
    };
    let path_prefix = if parsed.path() == "/" {
        ""
    } else {
        parsed.path().trim_end_matches('/')
    };

    // 避免路径重复：如果 base_url 末尾已经包含 req_path 的前缀（如 /v1），
    // 只拼接 req_path 的剩余部分
    let final_req_path = if let Some(stripped) = strip_common_prefix(path_prefix, req_path) {
        stripped
    } else {
        req_path
    };

    Ok(format!(
        "{}{}{}",
        target_origin, path_prefix, final_req_path
    ))
}

fn strip_claude_desktop_prefix(req_path: &str) -> &str {
    const PREFIX: &str = "/claude-desktop";
    let Some(rest) = req_path.strip_prefix(PREFIX) else {
        return req_path;
    };
    if rest.is_empty() {
        "/"
    } else if rest.starts_with('/') || rest.starts_with('?') {
        rest
    } else {
        req_path
    }
}

const CODEX_BACKEND_PREFIX: &str = "/backend-api/codex";
const CODEX_OFFICIAL_CHATGPT_BASE_URL: &str = "https://chatgpt.com/backend-api/codex";
const CODEX_OFFICIAL_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

fn strip_codex_backend_prefix(req_path: &str) -> Option<&str> {
    let rest = req_path.strip_prefix(CODEX_BACKEND_PREFIX)?;
    if rest.is_empty() {
        Some("/")
    } else if rest.starts_with('/') || rest.starts_with('?') {
        Some(rest)
    } else {
        None
    }
}

fn resolve_codex_coexist_custom_model(
    db: &Database,
    session_token: &str,
    model: &str,
) -> Option<String> {
    let target = model.trim();
    if target.is_empty() {
        return None;
    }
    if let Ok(Some(raw)) =
        db.settings_get_value(crate::shared_runtime::CODEX_COEXIST_MODELS_SETTING_KEY)
    {
        if !raw.trim().is_empty() {
            if let Ok(map) =
                serde_json::from_str::<std::collections::BTreeMap<String, String>>(&raw)
            {
                return map
                    .iter()
                    .find(|(exposed, _)| exposed.eq_ignore_ascii_case(target))
                    .map(|(_, original)| original.clone());
            }
            if let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) {
                return list
                    .iter()
                    .any(|entry| entry.eq_ignore_ascii_case(target))
                    .then(|| target.to_string());
            }
            return None;
        }
    }
    let Ok(Some(session)) = db.proxy_session_get(session_token) else {
        return None;
    };
    let raw_aliases = session
        .client_profile_id
        .as_deref()
        .and_then(|pid| {
            db.settings_get_value(
                &crate::shared_runtime::model_mapping::alias_table_key_for_profile(pid),
            )
            .ok()
            .flatten()
        })
        .or_else(|| {
            db.settings_get_value(&crate::shared_runtime::model_mapping::alias_table_key(
                &session.api_key_id,
                "codex",
            ))
            .ok()
            .flatten()
        });
    raw_aliases
        .and_then(|raw| {
            serde_json::from_str::<std::collections::BTreeMap<String, String>>(&raw).ok()
        })
        .and_then(|map| {
            map.keys()
                .any(|k| k.eq_ignore_ascii_case(target))
                .then(|| target.to_string())
        })
}

fn strip_chatgpt_identity_headers(headers: &mut HeaderMap) {
    let to_remove: Vec<axum::http::header::HeaderName> = headers
        .keys()
        .filter(|name| {
            let lower = name.as_str().to_ascii_lowercase();
            matches!(
                lower.as_str(),
                "authorization" | "cookie" | "x-api-key" | "x-goog-api-key"
            ) || lower.starts_with("chatgpt-")
                || lower.starts_with("x-chatgpt-")
                || lower.starts_with("x-codex-")
                || lower.starts_with("openai-")
                || lower.starts_with("x-openai-")
                || lower.starts_with("oai-")
                || lower.starts_with("x-oai-")
        })
        .cloned()
        .collect();
    for name in to_remove {
        headers.remove(name);
    }
}

fn codex_official_upstream_url(headers: &HeaderMap, codex_rest: &str) -> String {
    let has_chatgpt_account = headers.contains_key("chatgpt-account-id");
    let bearer_is_api_key = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| {
            let trimmed = raw.trim();
            let rest = trimmed
                .strip_prefix("Bearer ")
                .or_else(|| trimmed.strip_prefix("bearer "))?;
            Some(rest.trim().starts_with("sk-"))
        })
        .unwrap_or(false);
    let base = if has_chatgpt_account || !bearer_is_api_key {
        CODEX_OFFICIAL_CHATGPT_BASE_URL
    } else {
        CODEX_OFFICIAL_OPENAI_BASE_URL
    };
    format!("{base}{codex_rest}")
}

#[allow(clippy::too_many_arguments)]
async fn forward_codex_official_passthrough(
    state: &Arc<ProxyState>,
    request_id: &str,
    method: axum::http::Method,
    codex_rest: &str,
    logged_req_path: &str,
    mut headers: HeaderMap,
    body_bytes: axum::body::Bytes,
    start_time: std::time::Instant,
    request_permits: RequestPermits,
) -> Result<Response<Body>, Response<Body>> {
    let upstream_url = codex_official_upstream_url(&headers, codex_rest);
    strip_hop_by_hop_headers(&mut headers);
    headers.remove("host");
    headers.remove("content-length");
    headers.remove("accept-encoding");

    let client = match crate::services::http_client::outbound_client_for_provider(None) {
        Ok(client) => client,
        Err(error) => {
            state.emit_console(ConsoleEvent::upstream_error(
                request_id,
                method.as_str(),
                logged_req_path,
                start_time.elapsed().as_millis() as u64,
                &upstream_url,
                Some("OpenAI Official"),
                None,
                &error,
            ));
            return Err(error_response(StatusCode::BAD_GATEWAY, &error));
        }
    };

    let upstream_resp =
        match build_upstream_request(&client, &method, &upstream_url, &headers, &body_bytes)
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(error) => {
                let message = error.to_string();
                state.emit_console(ConsoleEvent::upstream_error(
                    request_id,
                    method.as_str(),
                    logged_req_path,
                    start_time.elapsed().as_millis() as u64,
                    &upstream_url,
                    Some("OpenAI Official"),
                    None,
                    &message,
                ));
                return Err(error_response(StatusCode::BAD_GATEWAY, &message));
            }
        };

    let status = upstream_resp.status();
    let mut resp_headers = upstream_resp.headers().clone();
    strip_hop_by_hop_headers(&mut resp_headers);
    let is_streaming = resp_headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("text/event-stream"));

    state.emit_console(ConsoleEvent::ok(
        request_id,
        method.as_str(),
        logged_req_path,
        status.as_u16(),
        start_time.elapsed().as_millis() as u64,
        &upstream_url,
        Some("OpenAI Official"),
        None,
        is_streaming,
    ));

    let mut response = Response::builder().status(status.as_u16());
    for (name, value) in &resp_headers {
        if should_forward_response_header(name.as_str()) {
            if let Ok(v) = value.to_str() {
                response = response.header(name.as_str(), v);
            }
        }
    }

    let body_stream = upstream_resp.bytes_stream().map(move |chunk| {
        let _keep_permits = &request_permits;
        chunk.map_err(std::io::Error::other)
    });
    Ok(response
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| {
            Response::builder()
                .status(500)
                .body(Body::from("Internal error"))
                .unwrap()
        }))
}

/// 如果 req_path 的开头与 base_path 的结尾有公共部分（如 /v1），
/// 返回去掉公共部分后的 req_path
fn strip_common_prefix<'a>(base_path: &str, req_path: &'a str) -> Option<&'a str> {
    if base_path.is_empty() {
        return None;
    }

    // 例如：base_path = "/v1", req_path = "/v1/responses"
    // 应该返回 "/responses"
    if req_path.starts_with(base_path) {
        let rest = &req_path[base_path.len()..];
        // 确保剩余部分以 / 开头或为空
        if rest.is_empty() || rest.starts_with('/') {
            return Some(rest);
        }
    }

    None
}

fn build_official_upstream_url(upstream_family: UpstreamFamily, req_path: &str) -> String {
    match upstream_family {
        UpstreamFamily::Anthropic => format!(
            "{}{}",
            upstream_family.official_base_url(),
            req_path.strip_prefix("/claude").unwrap_or(req_path)
        ),
        UpstreamFamily::OpenAi => format!(
            "{}{}",
            upstream_family.official_base_url(),
            req_path.strip_prefix("/openai/v1").unwrap_or(req_path)
        ),
    }
}

/// Resolve an id the client picked from its model menu. Anything the served
/// catalog contains — namespaced alias or provider id — is forwarded exactly
/// as mapped, ahead of the family and fixed rules, because the person chose
/// that model by name. Ids outside the catalog keep the configured rules.
fn decode_catalog_alias(
    body_bytes: axum::body::Bytes,
    route: &RouteExecution,
) -> (axum::body::Bytes, bool) {
    if route.aliases.is_empty() {
        return (body_bytes, false);
    }
    let Ok(mut json) = serde_json::from_slice::<serde_json::Value>(&body_bytes) else {
        return (body_bytes, false);
    };
    let Some(model) = json
        .get("model")
        .and_then(serde_json::Value::as_str)
        .map(|model| model.trim().to_string())
    else {
        return (body_bytes, false);
    };
    let key = strip_one_m_model_suffix(&model);
    let Some(upstream) = route.aliases.get(key).map(String::as_str) else {
        return (body_bytes, false);
    };
    let target = upstream.trim();
    if target.is_empty() {
        return (body_bytes, false);
    }
    if key == target && model == target {
        return (body_bytes, true);
    }
    json["model"] = serde_json::Value::String(target.to_string());
    let rewritten =
        axum::body::Bytes::from(serde_json::to_vec(&json).unwrap_or_else(|_| body_bytes.to_vec()));
    (rewritten, true)
}

fn apply_model_mapping(body_bytes: axum::body::Bytes, route: &RouteExecution) -> axum::body::Bytes {
    if route.transparent {
        return body_bytes;
    }
    let (body_bytes, in_catalog) = decode_catalog_alias(body_bytes, route);
    if in_catalog {
        return body_bytes;
    }
    let mapping_str = match route.model_mapping.as_deref() {
        Some(s) if !s.is_empty() => s,
        _ if route_uses_openai_payload(route) => return body_bytes,
        _ => return strip_one_m_suffix(body_bytes),
    };

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ModelMapping {
        haiku: Option<String>,
        sonnet: Option<String>,
        opus: Option<String>,
        mode: Option<String>,
        model: Option<String>,
    }

    let scoped_mapping = crate::shared_runtime::model_mapping::upstream_mapping(
        mapping_str,
        route.cli_type.as_deref().unwrap_or("claude_code"),
    );
    let mapping: ModelMapping =
        match serde_json::from_str(scoped_mapping.as_deref().unwrap_or("{}")) {
            Ok(m) => m,
            Err(_) if route_uses_openai_payload(route) => return body_bytes,
            Err(_) => return strip_one_m_suffix(body_bytes),
        };

    let mode = mapping.mode.as_deref().unwrap_or_else(|| {
        if mapping.model.is_some() {
            "fixed"
        } else if matches!(route.cli_type.as_deref(), Some("claude" | "claude_code")) {
            "family"
        } else {
            "follow"
        }
    });
    if mode == "fixed" {
        let rewritten = rewrite_request_model(body_bytes, mapping.model.as_deref());
        return if route_uses_openai_payload(route) {
            rewritten
        } else {
            strip_one_m_suffix(rewritten)
        };
    }
    if mode != "family" || !matches!(route.cli_type.as_deref(), Some("claude" | "claude_code")) {
        return if route_uses_openai_payload(route) {
            body_bytes
        } else {
            strip_one_m_suffix(body_bytes)
        };
    }

    let mut json: serde_json::Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(_) => return body_bytes,
    };

    let model = match json.get("model").and_then(|m| m.as_str()) {
        Some(m) => m.to_string(),
        None => return body_bytes,
    };

    let model_without_context = strip_one_m_model_suffix(model.trim());
    let model_lower = model_without_context.to_lowercase();

    let family_mapped = if model_lower.contains("haiku") {
        mapping.haiku.as_deref().map(|m| m.to_string())
    } else if model_lower.contains("opus") {
        mapping.opus.as_deref().map(|m| m.to_string())
    } else if model_lower.contains("sonnet") {
        mapping.sonnet.as_deref().map(|m| m.to_string())
    } else {
        None
    };
    let mapped = family_mapped
        .map(|mapped| mapped.trim().to_string())
        .filter(|mapped| !mapped.is_empty());

    if let Some(mapped) = mapped {
        if mapped != model {
            json["model"] = serde_json::Value::String(mapped);
            let mapped_bytes = axum::body::Bytes::from(
                serde_json::to_vec(&json).unwrap_or_else(|_| body_bytes.to_vec()),
            );
            return strip_one_m_suffix(mapped_bytes);
        }
    }

    strip_one_m_suffix(body_bytes)
}

fn rewrite_request_model(
    body_bytes: axum::body::Bytes,
    target_model: Option<&str>,
) -> axum::body::Bytes {
    let target_model = match target_model.map(str::trim) {
        Some(model) if !model.is_empty() => model,
        _ => return body_bytes,
    };

    let mut json: serde_json::Value = match serde_json::from_slice(&body_bytes) {
        Ok(value) => value,
        Err(_) => return body_bytes,
    };

    if !json.get("model").is_some_and(serde_json::Value::is_string) {
        return body_bytes;
    }

    json["model"] = serde_json::Value::String(target_model.to_string());
    axum::body::Bytes::from(serde_json::to_vec(&json).unwrap_or_else(|_| body_bytes.to_vec()))
}

fn ensure_chat_completion_response_model(body: &mut Vec<u8>, request_model: Option<&str>) -> bool {
    let request_model = match request_model.map(str::trim) {
        Some(model) if !model.is_empty() => model,
        _ => return false,
    };
    let mut json = match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(serde_json::Value::Object(object)) => serde_json::Value::Object(object),
        _ => return false,
    };
    if json.get("model").is_some() {
        return false;
    }
    if !matches!(
        json.get("object").and_then(|value| value.as_str()),
        Some("chat.completion" | "chat.completion.chunk")
    ) {
        return false;
    }

    json["model"] = serde_json::Value::String(request_model.to_string());
    match serde_json::to_vec(&json) {
        Ok(normalized) => {
            *body = normalized;
            true
        }
        Err(_) => false,
    }
}

fn normalize_sse_model_lines(bytes: &[u8], request_model: &str) -> Vec<u8> {
    let mut normalized = Vec::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let (content, line_ending) = if let Some(content) = line.strip_suffix(b"\r\n") {
            (content, b"\r\n".as_slice())
        } else if let Some(content) = line.strip_suffix(b"\n") {
            (content, b"\n".as_slice())
        } else {
            (line, b"".as_slice())
        };
        let Some(mut payload) = content.strip_prefix(b"data:") else {
            normalized.extend_from_slice(line);
            continue;
        };
        while payload.first().is_some_and(u8::is_ascii_whitespace) {
            payload = &payload[1..];
        }
        if payload == b"[DONE]" {
            normalized.extend_from_slice(line);
            continue;
        }

        let mut json = payload.to_vec();
        if ensure_chat_completion_response_model(&mut json, Some(request_model)) {
            normalized.extend_from_slice(b"data: ");
            normalized.extend_from_slice(&json);
            normalized.extend_from_slice(line_ending);
        } else {
            normalized.extend_from_slice(line);
        }
    }
    normalized
}

struct SseModelNormalizingStream<S, E = reqwest::Error> {
    inner: S,
    request_model: Option<String>,
    buffer: Vec<u8>,
    pending_error: Option<E>,
    finished: bool,
}

impl<S, E> SseModelNormalizingStream<S, E> {
    fn new(inner: S, request_model: Option<String>) -> Self {
        Self {
            inner,
            request_model,
            buffer: Vec::new(),
            pending_error: None,
            finished: false,
        }
    }
}

impl<S, E> Stream for SseModelNormalizingStream<S, E>
where
    S: Stream<Item = Result<axum::body::Bytes, E>> + Unpin,
    E: Unpin,
{
    type Item = Result<axum::body::Bytes, E>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        let Some(request_model) = this.request_model.clone() else {
            return Pin::new(&mut this.inner).poll_next(cx);
        };
        if let Some(error) = this.pending_error.take() {
            return Poll::Ready(Some(Err(error)));
        }
        if this.finished {
            return Poll::Ready(None);
        }

        loop {
            match Pin::new(&mut this.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    this.buffer.extend_from_slice(&bytes);
                    let Some(last_newline) = this.buffer.iter().rposition(|byte| *byte == b'\n')
                    else {
                        if this.buffer.len() > MAX_SSE_MODEL_NORMALIZATION_LINE_BYTES {
                            // A malformed or exceptionally large event must not stall the
                            // downstream client or grow memory without bound. Once the limit is
                            // crossed, flush what we have and pass through the rest of this stream.
                            this.request_model = None;
                            return Poll::Ready(Some(Ok(axum::body::Bytes::from(std::mem::take(
                                &mut this.buffer,
                            )))));
                        }
                        continue;
                    };
                    let complete = this.buffer.drain(..=last_newline).collect::<Vec<_>>();
                    return Poll::Ready(Some(Ok(axum::body::Bytes::from(
                        normalize_sse_model_lines(&complete, &request_model),
                    ))));
                }
                Poll::Ready(Some(Err(error))) => {
                    if this.buffer.is_empty() {
                        return Poll::Ready(Some(Err(error)));
                    }
                    this.pending_error = Some(error);
                    let remaining = std::mem::take(&mut this.buffer);
                    return Poll::Ready(Some(Ok(axum::body::Bytes::from(
                        normalize_sse_model_lines(&remaining, &request_model),
                    ))));
                }
                Poll::Ready(None) => {
                    this.finished = true;
                    if this.buffer.is_empty() {
                        return Poll::Ready(None);
                    }
                    let remaining = std::mem::take(&mut this.buffer);
                    return Poll::Ready(Some(Ok(axum::body::Bytes::from(
                        normalize_sse_model_lines(&remaining, &request_model),
                    ))));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

fn route_uses_openai_payload(route: &RouteExecution) -> bool {
    matches!(
        route.cli_type.as_deref(),
        Some("codex") | Some("codex-app") | Some("grok")
    )
}

fn route_uses_bearer_auth(route: &RouteExecution, req_path: &str) -> bool {
    match route.auth_scheme {
        Some(UpstreamAuthScheme::Bearer) => return true,
        Some(UpstreamAuthScheme::XApiKey) => return false,
        Some(UpstreamAuthScheme::None) => return false,
        None => {}
    }

    match route.cli_type.as_deref() {
        Some("codex") | Some("codex-app") | Some("grok") => true,
        Some("claude") | Some("claude_code") | Some("claude_desktop") => false,
        Some(_) => false,
        None if is_codex_responses_request_path(req_path) => true,
        None => {
            let upstream_url_lower = route.upstream_url.to_ascii_lowercase();
            !upstream_url_lower.contains("anthropic")
                && (upstream_url_lower.contains("openai")
                    || upstream_url_lower.contains("/responses")
                    || req_path.contains("/responses"))
        }
    }
}

fn apply_upstream_auth_headers(
    headers: &mut HeaderMap,
    route: &RouteExecution,
    req_path: &str,
) -> Result<(), &'static str> {
    let Some(real_api_key) = route.real_api_key.as_deref() else {
        return Ok(());
    };

    if route.auth_scheme == Some(UpstreamAuthScheme::None) {
        headers.remove("x-api-key");
        headers.remove("x-goog-api-key");
        headers.remove("authorization");
        return Ok(());
    }

    if route_uses_bearer_auth(route, req_path) {
        let bearer = format!("Bearer {}", real_api_key);
        let value =
            HeaderValue::from_str(&bearer).map_err(|_| "API key contains invalid characters")?;
        headers.insert("authorization", value);
        headers.remove("x-api-key");
        headers.remove("x-goog-api-key");
    } else {
        let value = HeaderValue::from_str(real_api_key)
            .map_err(|_| "API key contains invalid characters")?;
        headers.insert("x-api-key", value);
        headers.remove("authorization");
        headers.remove("x-goog-api-key");
    }

    Ok(())
}

/// Send the User-Agent this key chose, when it chose one.
///
/// Replacement, not default: a chosen UA is a decision about what the upstream
/// should see, and it holds even when the caller is the real client. A value
/// that cannot travel is reported and skipped — it was stored before this
/// validation existed, and it must not take the request down with it.
fn apply_chosen_user_agent(headers: &mut HeaderMap, route: &RouteExecution, request_id: &str) {
    let Some(raw) = route.user_agent.as_deref() else {
        return;
    };

    let Some(value) = user_agent::parse_stored(Some(raw), request_id) else {
        return;
    };

    user_agent::apply(headers, &value);
}

/// Add the headers the provider's configuration asks for.
///
/// Additive: a header the client already sent is left exactly as sent, so a
/// provider can supply a default without overriding the caller's choice — the
/// same rule the session header follows. A rule that is not a usable header is
/// reported and skipped rather than failing the request it was meant to help.
fn apply_provider_headers(headers: &mut HeaderMap, route: &RouteExecution) {
    let Some(provider) = route.provider.as_ref() else {
        return;
    };
    let rules = crate::shared_runtime::request_headers::parse(provider.request_headers.as_deref());

    for (name, value) in rules {
        let Ok(header_name) = name.parse::<axum::http::header::HeaderName>() else {
            log::warn!(
                "provider {}: {:?} is not a header name; skipped",
                provider.id,
                name
            );
            continue;
        };
        if headers.contains_key(&header_name) {
            continue;
        }

        let base_url = route
            .gateway
            .as_ref()
            .map(|connection| connection.effective_base_url.as_str())
            .unwrap_or(provider.base_url.as_str());
        let resolved = crate::shared_runtime::request_headers::resolve(&value, base_url);
        match HeaderValue::from_str(&resolved) {
            Ok(header_value) => {
                headers.insert(header_name, header_value);
            }
            Err(_) => log::warn!(
                "provider {}: {} was not a valid header value; skipped",
                provider.id,
                name
            ),
        }
    }
}

fn strip_hop_by_hop_headers(headers: &mut HeaderMap) {
    gateway_connection::strip_hop_by_hop_headers(headers);
}

fn read_auth_scheme(config: &serde_json::Value) -> Option<UpstreamAuthScheme> {
    match config.get("authScheme").and_then(|value| value.as_str()) {
        Some("bearer") => Some(UpstreamAuthScheme::Bearer),
        Some("x-api-key") => Some(UpstreamAuthScheme::XApiKey),
        Some("none") => Some(UpstreamAuthScheme::None),
        _ => None,
    }
}

/// Strips the [1M] suffix that Claude Code appends to model names for 1M context.
const ONE_M_MARKER: &str = "[1M]";

/// `count_tokens` lives under the messages path, with or without a query.
fn is_count_tokens_path(req_path: &str) -> bool {
    req_path
        .split('?')
        .next()
        .unwrap_or(req_path)
        .trim_end_matches('/')
        .ends_with("/messages/count_tokens")
}

/// A deliberately rough estimate for the count_tokens fallback: ASCII counts
/// as a quarter token, everything else as one. Every surface that shows it
/// labels it as an estimate.
fn estimate_input_tokens(body: &serde_json::Value) -> Option<u64> {
    let mut text = String::new();
    for key in ["system", "messages", "tools"] {
        if let Some(value) = body.get(key) {
            if !value.is_null() {
                text.push_str(&value.to_string());
            }
        }
    }
    if text.is_empty() {
        return None;
    }
    let mut tokens = 0.0f64;
    for ch in text.chars() {
        tokens += if ch.is_ascii() { 0.25 } else { 1.0 };
    }
    Some((tokens.ceil() as u64).max(1))
}

fn strip_one_m_model_suffix(model: &str) -> &str {
    let trimmed = model.trim_end();
    let bytes = trimmed.as_bytes();
    let marker = ONE_M_MARKER.as_bytes();

    if bytes.len() >= marker.len()
        && bytes[bytes.len() - marker.len()..].eq_ignore_ascii_case(marker)
    {
        trimmed[..trimmed.len() - marker.len()].trim_end()
    } else {
        model
    }
}

fn strip_one_m_suffix(body_bytes: axum::body::Bytes) -> axum::body::Bytes {
    let mut json: serde_json::Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(_) => return body_bytes,
    };

    let model = match json.get("model").and_then(|m| m.as_str()) {
        Some(m) => m,
        None => return body_bytes,
    };

    let stripped = strip_one_m_model_suffix(model);
    if stripped != model {
        json["model"] = serde_json::Value::String(stripped.to_string());
        return axum::body::Bytes::from(
            serde_json::to_vec(&json).unwrap_or_else(|_| body_bytes.to_vec()),
        );
    }

    body_bytes
}

pub fn error_response(status: StatusCode, message: &str) -> Response<Body> {
    let body = serde_json::json!({ "error": message });
    let json = serde_json::to_string(&body)
        .unwrap_or_else(|_| r#"{"error":"internal error"}"#.to_string());
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(json))
        .unwrap_or_else(|_| Response::new(Body::from(r#"{"error":"internal error"}"#)))
}

fn should_forward_response_header(name: &str) -> bool {
    !matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
    )
}

async fn collect_response_body_limited<S>(mut stream: S, limit: usize) -> Result<Vec<u8>, String>
where
    S: Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Unpin,
{
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("Failed to read response: {}", error))?;
        if body.len().saturating_add(chunk.len()) > limit {
            return Err("Upstream response exceeds local size limit".to_string());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// 整流时读取上游拒绝体的上限：拒绝体只是几行 JSON，读不出来就按普通错误返回。
const MAX_RECTIFIER_ERROR_BODY_BYTES: usize = 1024 * 1024;

/// 鼓动上游响应体的统一类型：首次响应、整流重试后的响应、以及探测过前缀的流都用它。
type UpstreamByteStream =
    Pin<Box<dyn Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Send>>;

/// 上游响应。body 统一成字节流，整流重试后可以直接替换第一次的响应，
/// 后面的计费、控制台事件和转发逻辑不需要知道这是第几次请求的结果。
struct UpstreamResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: UpstreamByteStream,
}

impl UpstreamResponse {
    fn from_reqwest(response: reqwest::Response) -> Self {
        let status = response.status();
        let headers = response.headers().clone();
        Self {
            status,
            headers,
            body: Box::pin(response.bytes_stream()),
        }
    }

    fn buffered(status: StatusCode, headers: HeaderMap, bytes: Vec<u8>) -> Self {
        let bytes = axum::body::Bytes::from(bytes);
        Self {
            status,
            headers,
            body: Box::pin(futures::stream::once(async move {
                Ok::<axum::body::Bytes, reqwest::Error>(bytes)
            })),
        }
    }

    /// 把已经读出来的 SSE 前缀接回上游流：探测不会丢数据，也不会改变客户端看到的顺序。
    fn prefixed(
        status: StatusCode,
        headers: HeaderMap,
        prefix: Vec<u8>,
        rest: UpstreamByteStream,
    ) -> Self {
        let head = futures::stream::once(async move {
            Ok::<axum::body::Bytes, reqwest::Error>(axum::body::Bytes::from(prefix))
        });
        Self {
            status,
            headers,
            body: Box::pin(head.chain(rest)),
        }
    }
}

/// 探测 SSE 前缀的结论。
enum SsePrefix {
    /// 已经开始输出内容（或流结束），交给客户端。
    Content,
    /// 上游在流里自证拒绝了请求里的状态。
    Rejection(String),
}

/// 探测上限：只为了认出「一个字都还没输出就整轮被拒」，超了就按正常流放行。
const MAX_SSE_PEEK_BYTES: usize = 256 * 1024;

/// 探测等待上限：上游迟迟不出内容时立刻放行。整流最多让响应头晚这么久，
/// 客户端拿到第一个内容事件的时间不受影响。
const MAX_SSE_PEEK_DURATION: std::time::Duration = std::time::Duration::from_millis(1500);

/// 读 SSE 前缀，直到出现内容事件或明确的拒绝事件；已读字节原样返回。
/// 进度类事件（`response.created` / `in_progress`）不算内容，继续等。
async fn peek_sse_prefix(stream: &mut UpstreamByteStream) -> (Vec<u8>, SsePrefix) {
    let mut buffer: Vec<u8> = Vec::new();
    let mut cursor = 0usize;
    let deadline = tokio::time::Instant::now() + MAX_SSE_PEEK_DURATION;
    loop {
        while let Some((next, block)) = take_sse_event(&buffer, cursor) {
            cursor = next;
            match classify_sse_event(&block) {
                Some(SsePrefix::Rejection(message)) => {
                    return (buffer, SsePrefix::Rejection(message))
                }
                Some(SsePrefix::Content) => return (buffer, SsePrefix::Content),
                None => {}
            }
        }
        if buffer.len() >= MAX_SSE_PEEK_BYTES {
            return (buffer, SsePrefix::Content);
        }
        match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(chunk))) => buffer.extend_from_slice(&chunk),
            // 流结束、读取失败或等到上限：都没有可整流的前提，原样放行。
            _ => return (buffer, SsePrefix::Content),
        }
    }
}

/// 从 `from` 开始切出一个完整事件，返回（下一个起点，事件原文）。
fn take_sse_event(buffer: &[u8], from: usize) -> Option<(usize, String)> {
    if from >= buffer.len() {
        return None;
    }
    let tail = &buffer[from..];
    let lf = find_bytes(tail, b"\n\n").map(|index| (index + 2, index));
    let crlf = find_bytes(tail, b"\r\n\r\n").map(|index| (index + 4, index));
    let (consumed, end) = match (lf, crlf) {
        (Some(lf), Some(crlf)) if crlf.1 < lf.1 => crlf,
        (Some(lf), _) => lf,
        (None, Some(crlf)) => crlf,
        (None, None) => return None,
    };
    Some((
        from + consumed,
        String::from_utf8_lossy(&tail[..end]).into_owned(),
    ))
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// 单个 SSE 事件：有内容的按内容放行，等待类事件继续探测。
fn classify_sse_event(block: &str) -> Option<SsePrefix> {
    let mut data = String::new();
    for line in block.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("data:") {
            data.push_str(rest.trim_start());
        }
    }
    let data = data.trim();
    if data.is_empty() {
        return None;
    }
    if data == "[DONE]" {
        return Some(SsePrefix::Content);
    }
    let value: serde_json::Value = serde_json::from_str(data).ok()?;
    let kind = value
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let message = value
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            value
                .pointer("/response/error/message")
                .and_then(serde_json::Value::as_str)
        });
    match kind {
        "error" | "response.failed" => Some(match message {
            Some(message) if rectifier::is_rectifiable_message(message) => {
                SsePrefix::Rejection(message.to_string())
            }
            _ => SsePrefix::Content,
        }),
        "response.created" | "response.queued" | "response.in_progress" => None,
        _ => Some(SsePrefix::Content),
    }
}

/// 构造发往上游的请求；首次发送与整流后的重试共用同一份逻辑，
/// 保证两次请求只差 body。
fn build_upstream_request(
    client: &reqwest::Client,
    method: &axum::http::Method,
    upstream_url: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> reqwest::RequestBuilder {
    let mut builder = client.request(method.clone(), upstream_url);
    for (name, value) in headers {
        if let Ok(value) = value.to_str() {
            builder = builder.header(name.as_str(), value);
        }
    }
    if !body.is_empty() {
        builder = builder.body(body.to_vec());
    }
    builder
}

/// 发送请求失败的两类原因：连接级错误，以及读取整流所需拒绝体时的错误。
enum UpstreamSendFailure {
    Transport(reqwest::Error),
    Rectifier(String),
}

/// Only a bound provider's saved opt-in enables `/responses` rectification.
fn responses_rectifier_enabled(route_execution: &RouteExecution) -> bool {
    route_execution
        .provider
        .as_ref()
        .is_some_and(|provider| provider.responses_rectifier)
}

/// 去掉资源绑定状态后对同一上游重试一次；没有可去掉的内容时返回 `None`。
async fn send_rectified_retry(
    client: &reqwest::Client,
    method: &axum::http::Method,
    route_execution: &RouteExecution,
    headers: &HeaderMap,
    body: &[u8],
    source: &str,
) -> Result<Option<(UpstreamResponse, rectifier::RectifyReport)>, UpstreamSendFailure> {
    let Some((sanitized, report)) = rectifier::sanitize_responses_request(body) else {
        return Ok(None);
    };

    log::warn!(
        "rectifier: {source} rejected resource-bound responses state, retrying once: reasoning={} ids={} encrypted={} include={}",
        report.removed_reasoning,
        report.removed_ids,
        report.removed_encrypted,
        report.removed_include,
    );

    let retry = build_upstream_request(
        client,
        method,
        &route_execution.upstream_url,
        headers,
        &sanitized,
    )
    .send()
    .await
    .map_err(UpstreamSendFailure::Transport)?;

    Ok(Some((UpstreamResponse::from_reqwest(retry), report)))
}

/// 发送请求；上游以「请求里的状态不属于我」为由拒绝 `/responses` 时，
/// 去掉资源绑定状态对同一上游重试一次（见 `proxy::rectifier`）。
///
/// 覆盖两种形态：
/// - HTTP 层拒绝（400/422/502），拒绝体里带原话；
/// - 先回 200 + SSE，再在第一个内容事件之前用错误事件拒绝。
///
/// 只在这一层做：后续的流式/非流式处理拿到的是最终响应，调用方无需感知重试。
async fn send_upstream_request(
    client: &reqwest::Client,
    method: &axum::http::Method,
    route_execution: &RouteExecution,
    headers: &HeaderMap,
    body: &[u8],
    req_path: &str,
) -> Result<(UpstreamResponse, Option<rectifier::RectifyReport>), UpstreamSendFailure> {
    let first =
        build_upstream_request(client, method, &route_execution.upstream_url, headers, body)
            .send()
            .await
            .map_err(UpstreamSendFailure::Transport)?;

    let status = first.status();

    // 只有 /responses 会携带上游签发的状态；供应商关掉整流时完全不介入。
    if !is_codex_responses_request_path(req_path) || !responses_rectifier_enabled(route_execution) {
        return Ok((UpstreamResponse::from_reqwest(first), None));
    }

    // 请求里没有上游签发的状态时，整流不可能生效：直接透传，不缓冲、不探测、不多等。
    if !rectifier::carries_resource_bound_state(body) {
        return Ok((UpstreamResponse::from_reqwest(first), None));
    }

    // ① HTTP 层拒绝：普通 400（模型名、参数）也落在候选状态里，下面按错误原话再筛一层。
    if matches!(status.as_u16(), 400 | 422 | 502) {
        let resp_headers = first.headers().clone();
        let bytes = match collect_response_body_limited(
            first.bytes_stream(),
            MAX_RECTIFIER_ERROR_BODY_BYTES,
        )
        .await
        {
            Ok(bytes) => bytes,
            Err(error) => return Err(UpstreamSendFailure::Rectifier(error)),
        };
        let text = String::from_utf8_lossy(&bytes);

        if rectifier::is_rectifiable_rejection(status.as_u16(), &text) {
            if let Some((response, report)) =
                send_rectified_retry(client, method, route_execution, headers, body, "http").await?
            {
                return Ok((response, Some(report)));
            }
        }

        // 上游没有自证「状态不属于我」时原样返回；已读进内存的响应体由后面的流程照常处理。
        return Ok((
            UpstreamResponse::buffered(status, resp_headers, bytes),
            None,
        ));
    }

    // ② 先 200、再在流里报错：只探测到「还没有任何内容输出」为止。
    let is_event_stream = first
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/event-stream"));
    if status.is_success() && is_event_stream {
        let resp_headers = first.headers().clone();
        let mut stream: UpstreamByteStream = Box::pin(first.bytes_stream());
        let (prefix, decision) = peek_sse_prefix(&mut stream).await;

        if let SsePrefix::Rejection(message) = decision {
            if rectifier::is_rectifiable_rejection(400, &message) {
                if let Some((response, report)) =
                    send_rectified_retry(client, method, route_execution, headers, body, "stream")
                        .await?
                {
                    return Ok((response, Some(report)));
                }
            }
        }

        return Ok((
            UpstreamResponse::prefixed(status, resp_headers, prefix, stream),
            None,
        ));
    }

    Ok((UpstreamResponse::from_reqwest(first), None))
}

fn decompress_limited(data: &[u8], encoding: &str, limit: usize) -> Result<Vec<u8>, String> {
    let encodings = encoding
        .split(',')
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty() && value != "identity")
        .collect::<Vec<_>>();
    if encodings.is_empty() {
        return if data.len() <= limit {
            Ok(data.to_vec())
        } else {
            Err("Decoded response exceeds local capture limit".to_string())
        };
    };

    let mut decoded = data.to_vec();
    for current_encoding in encodings.iter().rev() {
        decoded = match current_encoding.as_str() {
            "gzip" => read_decoded_limited(flate2::read::GzDecoder::new(decoded.as_slice()), limit),
            "br" => {
                read_decoded_limited(brotli::Decompressor::new(decoded.as_slice(), 4096), limit)
            }
            "deflate" => decode_deflate_limited(&decoded, limit),
            unsupported => {
                return Err(format!(
                    "Unsupported response content encoding: {}",
                    unsupported
                ))
            }
        }?;
    }

    Ok(decoded)
}

fn read_decoded_limited<R: std::io::Read>(reader: R, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;

    let mut decoded = Vec::new();
    reader
        .take(limit as u64 + 1)
        .read_to_end(&mut decoded)
        .map_err(|error| format!("Failed to decode bounded response: {}", error))?;
    if decoded.len() > limit {
        Err("Decoded response exceeds local capture limit".to_string())
    } else {
        Ok(decoded)
    }
}

fn decode_deflate_limited(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    read_decoded_limited(flate2::read::ZlibDecoder::new(data), limit)
        .or_else(|_| read_decoded_limited(flate2::read::DeflateDecoder::new(data), limit))
}

#[derive(Clone)]
struct LogContext {
    db: Arc<Mutex<crate::db::Database>>,
    session_token: String,
    provider_id: String,
    api_key_id: String,
    project_id: Option<String>,
    request_model: Option<String>,
    upstream_request_model: Option<String>,
    request_kind: Option<String>,
    /// The proxy request id, shared with this request's console events so the
    /// two can be joined later.
    request_id: String,
    status_code: Option<u16>,
    start_time: std::time::Instant,
    path: String,
    response_content_type: String,
    /// First generated content observed live; absent for buffered responses.
    first_token_ms: Option<i64>,
    /// Updated only by new generated content, never by heartbeats or usage.
    last_token_ms: Option<i64>,
    /// Arrival time of the last bytes, including an SSE line flushed at EOF.
    last_chunk_ms: Option<i64>,
    // Snapshot names for request_logs persistence
    key_alias: Option<String>,
    provider_name: Option<String>,
    project_name: Option<String>,
}

/// Mirrors what the streaming-response success emitter needs. Kept separate
/// from `LogContext` because PassThrough responses (no session) still need to
/// emit a console event even though there's nothing to record in `request_logs`.
struct StreamConsoleCtx {
    state: Arc<ProxyState>,
    request_id: String,
    method: String,
    path: String,
    upstream_url: String,
    start_time: std::time::Instant,
    status: u16,
    provider_name: Option<String>,
    key_alias: Option<String>,
    /// Request headers captured at entry, for detail-mode emission.
    request_headers: hyper::HeaderMap,
    /// Request body captured at entry, for detail-mode emission.
    request_body: Vec<u8>,
    /// Upstream response headers captured before body streaming begins.
    response_headers: hyper::HeaderMap,
}

fn has_billable_usage(usage: &usage_parser::TokenUsage) -> bool {
    usage.input_tokens > 0
        || usage.output_tokens > 0
        || usage.cache_read_tokens > 0
        || usage.cache_creation_tokens > 0
}

/// What actually happened to a request. See `docs/v3.7.0/failed-request-logging.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestOutcome {
    Success,
    ClientError,
    UpstreamError,
    TransportError,
}

impl RequestOutcome {
    fn from_status(status: u16) -> Self {
        match status {
            200..=299 => RequestOutcome::Success,
            400..=499 => RequestOutcome::ClientError,
            _ => RequestOutcome::UpstreamError,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            RequestOutcome::Success => "success",
            RequestOutcome::ClientError => "client_error",
            RequestOutcome::UpstreamError => "upstream_error",
            RequestOutcome::TransportError => "transport_error",
        }
    }
}

const MAX_ERROR_MESSAGE_BYTES: usize = 1024;

/// Pull a human-readable message out of an upstream error body.
///
/// Only the message field is kept — never the whole body — so response content
/// does not end up in `request_logs`.
fn extract_error_message(body: &str) -> Option<String> {
    if body.trim().is_empty() {
        return None;
    }

    let extracted = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| {
            // Anthropic: {"error": {"message": ...}} / OpenAI: same shape.
            // Some gateways answer with a bare {"message": ...}.
            json.get("error")
                .and_then(|e| e.get("message"))
                .or_else(|| json.get("error").and_then(|e| e.as_str().map(|_| e)))
                .or_else(|| json.get("message"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| body.trim().to_string());

    Some(truncate_bytes(&extracted, MAX_ERROR_MESSAGE_BYTES))
}

fn truncate_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

fn normalize_model_name(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(str::to_string)
}

fn record_usage(
    ctx: &LogContext,
    usage: &usage_parser::TokenUsage,
    model: Option<&str>,
    is_streaming: bool,
    outcome: RequestOutcome,
    error_message: Option<String>,
) {
    let latency_ms = ctx.start_time.elapsed().as_millis() as i64;
    let response_model = normalize_model_name(model);
    let upstream_request_model = normalize_model_name(ctx.upstream_request_model.as_deref());
    let request_model = normalize_model_name(ctx.request_model.as_deref());
    let model_name = response_model
        .as_deref()
        .or(upstream_request_model.as_deref())
        .or(request_model.as_deref())
        .unwrap_or("unknown");

    let log = RequestLog {
        id: nanoid::nanoid!(),
        provider_id: Some(ctx.provider_id.clone()),
        api_key_id: Some(ctx.api_key_id.clone()),
        project_id: ctx.project_id.clone(),
        session_id: Some(ctx.session_token.clone()),
        model: Some(model_name.to_string()),
        request_model,
        upstream_request_model,
        response_model,
        request_kind: ctx.request_kind.clone(),
        request_id: Some(ctx.request_id.clone()),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_read_tokens: usage.cache_read_tokens,
        cache_creation_tokens: usage.cache_creation_tokens,
        latency_ms: Some(latency_ms),
        first_token_ms: ctx.first_token_ms,
        last_token_ms: ctx.last_token_ms,
        status_code: ctx.status_code.map(i32::from),
        error_message,
        outcome: Some(outcome.as_str().to_string()),
        is_streaming,
        created_at: chrono::Utc::now().to_rfc3339(),
        key_alias: ctx.key_alias.clone(),
        provider_name: ctx.provider_name.clone(),
        project_name: ctx.project_name.clone(),
    };

    if let Ok(db) = ctx.db.lock() {
        if let Err(e) = db.request_log_create(&log) {
            log::error!("Failed to record usage log: {}", e);
            return;
        }
    } else {
        log::error!("Failed to lock database for usage recording");
    }
}

struct UsageTrackingStream<S> {
    inner: S,
    accumulator: usage_parser::StreamUsageAccumulator,
    log_ctx: Option<LogContext>,
    console_ctx: Option<StreamConsoleCtx>,
    finished: bool,
    /// Upstream `Content-Encoding` (gzip/br/deflate or empty). reqwest is built
    /// without auto-decompression, so the streaming path must decompress itself.
    content_encoding: String,
    /// Snapshot of detail-mode at stream start. If it was enabled, buffer enough
    /// bytes to render response details even for non-billable streams.
    detail_capture: bool,
    /// Bounded capture used for compressed usage parsing or Console details.
    /// Bytes forwarded to the client are always the untouched originals.
    capture_buffer: Vec<u8>,
    capture_truncated: bool,
    _request_permits: Option<RequestPermits>,
}

impl<S> UsageTrackingStream<S> {
    /// Classify how the stream really ended. A 200 SSE response is only a
    /// success when it carried its protocol-level completion marker; a stream
    /// cut after `message_start` must not be recorded as a successful request.
    fn stream_terminal(&self) -> (RequestOutcome, Option<String>) {
        let status = self
            .log_ctx
            .as_ref()
            .and_then(|ctx| ctx.status_code)
            .or_else(|| self.console_ctx.as_ref().map(|ctx| ctx.status))
            .unwrap_or(0);
        let usage = self.accumulator.get_usage().unwrap_or_default();
        if !(200..=299).contains(&status) {
            (
                RequestOutcome::from_status(status),
                Some(format!("Upstream returned HTTP {}", status)),
            )
        } else if !self.accumulator.completed() {
            (
                RequestOutcome::TransportError,
                Some("Stream ended before completion".to_string()),
            )
        } else if has_billable_usage(&usage) {
            (RequestOutcome::Success, None)
        } else {
            (
                RequestOutcome::TransportError,
                Some("Stream completed without usage".to_string()),
            )
        }
    }

    fn finalize_usage(&mut self, transport_error: Option<String>) -> bool {
        let previous = self.accumulator.output_event_count();
        self.accumulator.flush();
        self.observe_output(previous);
        let (terminal_outcome, terminal_message) = self.stream_terminal();
        let Some(log_ctx) = self.log_ctx.take() else {
            return false;
        };

        let usage = self.accumulator.get_usage().unwrap_or_default();
        let billable = has_billable_usage(&usage);
        let (outcome, error_message) = match transport_error {
            Some(error_message) => (RequestOutcome::TransportError, Some(error_message)),
            None => (terminal_outcome, terminal_message),
        };
        record_usage(
            &log_ctx,
            &usage,
            self.accumulator.model.as_deref(),
            true,
            outcome,
            error_message.map(|message| truncate_bytes(&message, MAX_ERROR_MESSAGE_BYTES)),
        );
        billable
    }

    fn observe_output(&mut self, previous_output_events: usize) {
        // Compressed streams are decoded only at completion, so their true
        // first-output time cannot be recovered from the final capture.
        if self.content_encoding.is_empty()
            && self.accumulator.output_event_count() > previous_output_events
        {
            if let Some(ctx) = self.log_ctx.as_mut() {
                if let Some(elapsed_ms) = ctx.last_chunk_ms {
                    ctx.first_token_ms.get_or_insert(elapsed_ms);
                    ctx.last_token_ms = Some(elapsed_ms);
                }
            }
        }
    }

    fn parse_compressed_capture(&mut self) {
        if self.content_encoding.is_empty() || self.capture_buffer.is_empty() {
            return;
        }
        match decompress_limited(
            &self.capture_buffer,
            &self.content_encoding,
            MAX_DECOMPRESSED_CAPTURE_BYTES,
        ) {
            Ok(decoded) => self.accumulator.process_bytes(&decoded),
            Err(error) => {
                log::debug!("Compressed stream capture is not parseable: {}", error);
            }
        }
    }

    fn emit_cancelled(&mut self) {
        let Some(ctx) = self.console_ctx.take() else {
            return;
        };
        ctx.state.emit_console(ConsoleEvent::cancelled(
            &ctx.request_id,
            &ctx.method,
            &ctx.path,
            Some(ctx.status),
            ctx.start_time.elapsed().as_millis() as u64,
            &ctx.upstream_url,
            ctx.provider_name.as_deref(),
            ctx.key_alias.as_deref(),
        ));
    }
}

impl<S> Drop for UsageTrackingStream<S> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.parse_compressed_capture();
        let _ = self.finalize_usage(Some(
            "Client disconnected before stream completion".to_string(),
        ));
        self.emit_cancelled();
    }
}

impl<S> Stream for UsageTrackingStream<S>
where
    S: Stream<Item = Result<axum::body::Bytes, reqwest::Error>> + Unpin,
{
    type Item = Result<axum::body::Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();

        if this.finished {
            return Poll::Ready(None);
        }

        match Pin::new(&mut this.inner).poll_next(cx) {
            Poll::Ready(Some(Ok(bytes))) => {
                if this.content_encoding.is_empty() {
                    if let Some(ctx) = this.log_ctx.as_mut() {
                        ctx.last_chunk_ms = Some(ctx.start_time.elapsed().as_millis() as i64);
                    }
                    // Pass-through streams have no log context, but the console
                    // still needs the completion marker to avoid reporting a
                    // successful 200 stream as truncated.
                    let previous = this.accumulator.output_event_count();
                    this.accumulator.process_bytes(&bytes);
                    this.observe_output(previous);
                    if this.detail_capture {
                        append_bounded_tail(
                            &mut this.capture_buffer,
                            &bytes,
                            MAX_STREAM_DETAIL_CAPTURE_BYTES,
                        );
                    }
                } else if !this.capture_truncated && (this.log_ctx.is_some() || this.detail_capture)
                {
                    if this.capture_buffer.len().saturating_add(bytes.len())
                        <= MAX_COMPRESSED_STREAM_CAPTURE_BYTES
                    {
                        this.capture_buffer.extend_from_slice(&bytes);
                    } else {
                        this.capture_buffer.clear();
                        this.capture_truncated = true;
                        log::warn!(
                            "Compressed stream capture exceeded local limit; usage/details skipped"
                        );
                    }
                }
                Poll::Ready(Some(Ok(bytes)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.finished = true;

                // Flush accumulated usage before reporting error.
                this.parse_compressed_capture();
                let err_text = e.to_string();
                let _ = this.finalize_usage(Some(err_text.clone()));
                if let Some(ctx) = this.console_ctx.take() {
                    ctx.state.emit_console(ConsoleEvent::upstream_error(
                        &ctx.request_id,
                        &ctx.method,
                        &ctx.path,
                        ctx.start_time.elapsed().as_millis() as u64,
                        &ctx.upstream_url,
                        ctx.provider_name.as_deref(),
                        ctx.key_alias.as_deref(),
                        &err_text,
                    ));
                }
                Poll::Ready(Some(Err(std::io::Error::other(err_text))))
            }
            Poll::Ready(None) => {
                this.finished = true;
                let decoded = if this.capture_buffer.is_empty() {
                    Vec::new()
                } else if this.content_encoding.is_empty() {
                    std::mem::take(&mut this.capture_buffer)
                } else {
                    decompress_limited(
                        &this.capture_buffer,
                        &this.content_encoding,
                        MAX_DECOMPRESSED_CAPTURE_BYTES,
                    )
                    .unwrap_or_else(|error| {
                        log::warn!("Skipping compressed stream capture: {}", error);
                        Vec::new()
                    })
                };
                // Feed the decompressed compressed capture before classifying the
                // terminal state; uncompressed chunks were already consumed live.
                if !this.content_encoding.is_empty() && !decoded.is_empty() {
                    this.accumulator.process_bytes(&decoded);
                }
                // Process a final unterminated SSE line before classifying, so the
                // console event and the request log agree when the completion
                // marker arrived without a trailing newline.
                let previous = this.accumulator.output_event_count();
                this.accumulator.flush();
                this.observe_output(previous);
                let (terminal_outcome, terminal_message) = this.stream_terminal();
                if let Some(log_ctx) = this.log_ctx.as_ref() {
                    let diagnostics = (
                        log_ctx.path.clone(),
                        log_ctx.status_code,
                        log_ctx.response_content_type.clone(),
                    );
                    if !this.finalize_usage(None) {
                        log::debug!(
                            "Streaming response ended without billable usage; path={}, status={:?}, content_type={}, diagnostics={}",
                            diagnostics.0,
                            diagnostics.1,
                            diagnostics.2,
                            this.accumulator.diagnostics_summary()
                        );
                    }
                }
                if let Some(ctx) = this.console_ctx.take() {
                    let detail_mode = this.detail_capture;
                    let request_content_type = ctx
                        .request_headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let response_content_type = ctx
                        .response_headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let (req_h, req_b, _resp_h, _resp_b) =
                        crate::proxy::console::build_detail_fields_with_content_type(
                            &ctx.request_headers,
                            &ctx.request_body,
                            &ctx.response_headers,
                            &decoded,
                            request_content_type,
                            response_content_type,
                            detail_mode,
                        );
                    let mut evt = if matches!(terminal_outcome, RequestOutcome::Success) {
                        ConsoleEvent::ok(
                            &ctx.request_id,
                            &ctx.method,
                            &ctx.path,
                            ctx.status,
                            ctx.start_time.elapsed().as_millis() as u64,
                            &ctx.upstream_url,
                            ctx.provider_name.as_deref(),
                            ctx.key_alias.as_deref(),
                            true,
                        )
                    } else {
                        let message = terminal_message
                            .clone()
                            .unwrap_or_else(|| "Streaming failed".to_string());
                        ConsoleEvent::upstream_response_error(
                            &ctx.request_id,
                            &ctx.method,
                            &ctx.path,
                            ctx.status,
                            ctx.start_time.elapsed().as_millis() as u64,
                            &ctx.upstream_url,
                            ctx.provider_name.as_deref(),
                            ctx.key_alias.as_deref(),
                            &message,
                        )
                    };
                    if detail_mode {
                        if let ConsoleEvent::Request {
                            ref mut request_headers,
                            ref mut request_body,
                            ref mut response_headers,
                            ref mut response_body,
                            ..
                        } = evt
                        {
                            *request_headers = req_h;
                            *request_body = req_b;
                            *response_headers = _resp_h;
                            *response_body = _resp_b;
                        }
                    }
                    ctx.state.emit_console(evt);
                }
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

fn append_bounded_tail(buffer: &mut Vec<u8>, chunk: &[u8], limit: usize) {
    if chunk.len() >= limit {
        buffer.clear();
        buffer.extend_from_slice(&chunk[chunk.len() - limit..]);
        return;
    }

    let overflow = buffer
        .len()
        .saturating_add(chunk.len())
        .saturating_sub(limit);
    if overflow > 0 {
        buffer.drain(..overflow);
    }
    buffer.extend_from_slice(chunk);
}

fn to_ws_url(http_url: &str) -> String {
    if http_url.starts_with("https://") {
        format!("wss://{}", &http_url[8..])
    } else if http_url.starts_with("http://") {
        format!("ws://{}", &http_url[7..])
    } else {
        http_url.to_string()
    }
}

trait WebSocketIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T> WebSocketIo for T where T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}

type BoxedWebSocketIo = Box<dyn WebSocketIo>;
type UpstreamWebSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<BoxedWebSocketIo>>;

fn build_upstream_ws_request(
    upstream_url: &str,
    incoming_headers: &HeaderMap,
    route: &RouteExecution,
    req_path: &str,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, String> {
    use tokio_tungstenite::tungstenite;

    // The WebSocket handshake uses the same provider-header/auth/UA policy as
    // HTTP; only the transport-specific handshake headers are left to
    // tokio-tungstenite (which also generates Host and the Sec-WebSocket-* set).
    let mut forwarded_headers = if let (Some(provider), Some(connection)) =
        (route.provider.as_ref(), route.gateway.as_ref())
    {
        gateway_connection::build_headers_with_style(
            Some(incoming_headers),
            provider,
            connection,
            GatewayTraffic::WebSocket,
            None,
            route.inbound_style,
        )
        .map_err(|error| error)?
    } else {
        let mut headers = incoming_headers.clone();
        apply_upstream_auth_headers(&mut headers, route, req_path).map_err(str::to_string)?;
        strip_hop_by_hop_headers(&mut headers);
        apply_chosen_user_agent(&mut headers, route, "WebSocket handshake");
        headers
    };
    for name in [
        "host",
        "content-length",
        "sec-websocket-key",
        "sec-websocket-version",
        "sec-websocket-extensions",
    ] {
        forwarded_headers.remove(name);
    }

    let mut request = tungstenite::http::Request::builder()
        .uri(upstream_url)
        .header("Host", extract_host(upstream_url).unwrap_or_default())
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header(
            "Sec-WebSocket-Key",
            tungstenite::handshake::client::generate_key(),
        )
        .body(())
        .map_err(|error| format!("Failed to build upstream WebSocket request: {}", error))?;
    for (name, value) in &forwarded_headers {
        request.headers_mut().append(name.clone(), value.clone());
    }

    Ok(request)
}

async fn connect_upstream_websocket(
    request: tokio_tungstenite::tungstenite::http::Request<()>,
    proxy_url: Option<&str>,
) -> Result<
    (
        UpstreamWebSocket,
        tokio_tungstenite::tungstenite::handshake::client::Response,
    ),
    String,
> {
    let proxy_url = proxy_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    match tokio::time::timeout(WS_CONNECT_TIMEOUT, async move {
        let upstream_url = url::Url::parse(&request.uri().to_string())
            .map_err(|error| format!("Invalid upstream WebSocket URL: {}", error))?;
        let stream = open_websocket_transport(&upstream_url, proxy_url.as_deref()).await?;
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_WS_FRAME_BYTES))
            .max_write_buffer_size(MAX_WS_WRITE_BUFFER_BYTES);
        tokio_tungstenite::client_async_tls_with_config(request, stream, Some(config), None)
            .await
            .map_err(|error| format!("Upstream WebSocket error: {}", error))
    })
    .await
    {
        Ok(Ok(connection)) => Ok(connection),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(format!(
            "Upstream WebSocket connection timed out after {} seconds",
            WS_CONNECT_TIMEOUT.as_secs()
        )),
    }
}

async fn open_websocket_transport(
    upstream_url: &url::Url,
    proxy_url: Option<&str>,
) -> Result<BoxedWebSocketIo, String> {
    let upstream_host = upstream_url
        .host_str()
        .ok_or_else(|| "Upstream WebSocket URL has no host".to_string())?;
    let upstream_port = upstream_url
        .port_or_known_default()
        .ok_or_else(|| "Upstream WebSocket URL has no port".to_string())?;

    let Some(proxy_url) = proxy_url else {
        let stream = tokio::net::TcpStream::connect((upstream_host, upstream_port))
            .await
            .map_err(|error| format!("Failed to connect upstream WebSocket: {}", error))?;
        stream
            .set_nodelay(true)
            .map_err(|error| format!("Failed to configure upstream WebSocket: {}", error))?;
        return Ok(Box::new(stream));
    };

    let parsed_proxy = url::Url::parse(proxy_url)
        .map_err(|error| format!("Invalid WebSocket proxy URL: {}", error))?;
    if !matches!(parsed_proxy.scheme(), "http" | "https") {
        return Err("WebSocket proxy must use http:// or https://".to_string());
    }
    let proxy_host = parsed_proxy
        .host_str()
        .ok_or_else(|| "WebSocket proxy URL has no host".to_string())?;
    let proxy_port = parsed_proxy
        .port_or_known_default()
        .ok_or_else(|| "WebSocket proxy URL has no port".to_string())?;
    let tcp = tokio::net::TcpStream::connect((proxy_host, proxy_port))
        .await
        .map_err(|error| format!("Failed to connect WebSocket proxy: {}", error))?;
    tcp.set_nodelay(true)
        .map_err(|error| format!("Failed to configure WebSocket proxy: {}", error))?;

    let mut stream: BoxedWebSocketIo = if parsed_proxy.scheme() == "https" {
        let connector = tokio_native_tls::native_tls::TlsConnector::new()
            .map_err(|error| format!("Failed to create WebSocket proxy TLS: {}", error))?;
        let connector = tokio_native_tls::TlsConnector::from(connector);
        let tls = connector
            .connect(proxy_host, tcp)
            .await
            .map_err(|error| format!("Failed to establish WebSocket proxy TLS: {}", error))?;
        Box::new(tls)
    } else {
        Box::new(tcp)
    };

    let authority = format_host_port(upstream_host, upstream_port);
    establish_http_connect_tunnel(&mut stream, &authority, &parsed_proxy).await?;
    Ok(stream)
}

async fn establish_http_connect_tunnel(
    stream: &mut BoxedWebSocketIo,
    authority: &str,
    proxy_url: &url::Url,
) -> Result<(), String> {
    use base64::Engine as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let proxy_authorization = if proxy_url.username().is_empty() {
        String::new()
    } else {
        let username = urlencoding::decode(proxy_url.username())
            .map_err(|_| "Invalid WebSocket proxy username".to_string())?;
        let password = proxy_url
            .password()
            .map(urlencoding::decode)
            .transpose()
            .map_err(|_| "Invalid WebSocket proxy password".to_string())?
            .unwrap_or_default();
        let credential =
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", username, password));
        format!("Proxy-Authorization: Basic {}\r\n", credential)
    };
    let request =
        format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n{proxy_authorization}\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| format!("Failed to write WebSocket proxy CONNECT: {}", error))?;
    stream
        .flush()
        .await
        .map_err(|error| format!("Failed to flush WebSocket proxy CONNECT: {}", error))?;

    const MAX_PROXY_RESPONSE_HEADER_BYTES: usize = 16 * 1024;
    let mut response = Vec::new();
    let mut chunk = [0u8; 1024];
    while !response.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream
            .read(&mut chunk)
            .await
            .map_err(|error| format!("Failed to read WebSocket proxy CONNECT: {}", error))?;
        if read == 0 {
            return Err("WebSocket proxy closed during CONNECT".to_string());
        }
        if response.len().saturating_add(read) > MAX_PROXY_RESPONSE_HEADER_BYTES {
            return Err("WebSocket proxy CONNECT response header is too large".to_string());
        }
        response.extend_from_slice(&chunk[..read]);
    }

    let status_line = String::from_utf8_lossy(&response)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string();
    let status = status_line.split_whitespace().nth(1).unwrap_or_default();
    if status != "200" {
        return Err(format!("WebSocket proxy CONNECT failed: {}", status_line));
    }
    Ok(())
}

fn format_host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{}]:{}", host, port)
    } else {
        format!("{}:{}", host, port)
    }
}

fn axum_close_to_upstream(
    frame: Option<AxumCloseFrame>,
) -> Option<tokio_tungstenite::tungstenite::protocol::CloseFrame> {
    frame.map(
        |frame| tokio_tungstenite::tungstenite::protocol::CloseFrame {
            code: frame.code.into(),
            reason: frame.reason.to_string().into(),
        },
    )
}

fn upstream_close_to_axum(
    frame: Option<tokio_tungstenite::tungstenite::protocol::CloseFrame>,
) -> Option<AxumCloseFrame> {
    frame.map(|frame| AxumCloseFrame {
        code: frame.code.into(),
        reason: frame.reason.to_string().into(),
    })
}

/// Which side a WebSocket relay failure came from. A client abort is a
/// cancellation, not an upstream error.
enum WsRelayFailure {
    Client(String),
    Upstream(String),
    Policy,
}

/// Re-read persisted authorization for every application frame of a gateway WS.
/// Re-check that the gateway session and its bound provider/key are still active
/// before forwarding another WebSocket frame.
fn gateway_ws_frame_allowed(db: &Arc<Mutex<Database>>, route: &RouteExecution) -> bool {
    if !route.transparent {
        return true;
    }
    let Some(context) = route.log_ctx.as_ref() else {
        return false;
    };
    let Ok(db) = db.lock() else {
        return false;
    };
    let Ok(Some(session)) = db.proxy_session_get(&context.session_token) else {
        return false;
    };
    if !session.is_active
        || session.revoked_at.is_some()
        || session
            .expires_at
            .as_deref()
            .is_some_and(session_time_has_passed)
        || session.provider_id != context.provider_id
        || session.api_key_id != context.api_key_id
    {
        return false;
    }
    let Ok(Some(provider)) = db.provider_get(&session.provider_id) else {
        return false;
    };
    let Ok(Some(key)) = db.api_key_get(&session.api_key_id) else {
        return false;
    };
    provider.is_active && key.is_active && !key.is_exhausted && key.provider_id == provider.id
}

fn gateway_ws_text_frame_allowed(
    db: &Arc<Mutex<Database>>,
    route: &RouteExecution,
    text: &str,
) -> bool {
    if !gateway_ws_frame_allowed(db, route) {
        return false;
    }
    if !route.transparent
        || !route
            .gateway
            .as_ref()
            .is_some_and(|g| g.strict_model_catalog)
    {
        return true;
    }
    let Some(provider) = route.provider.as_ref() else {
        return false;
    };
    let Ok(db) = db.lock() else {
        return false;
    };
    let Ok(catalog) = db.provider_model_catalog_get(&provider.id) else {
        return false;
    };
    let allowed: Vec<String> = catalog.models.into_iter().map(|m| m.id).collect();
    gateway_model_policy::validate_gateway_ws_text_frame(&allowed, text).is_ok()
}

/// Relay frames until either side closes. Returns `Some(failure)` when the relay
/// ended because of a transport error, so the caller can emit a terminal
/// console event instead of leaving the request looking like a successful
/// upgrade forever.
async fn ws_relay(
    mut client: WebSocket,
    mut upstream: UpstreamWebSocket,
    route: RouteExecution,
    db: Arc<Mutex<Database>>,
) -> Option<WsRelayFailure> {
    use tokio_tungstenite::tungstenite;

    let mut close_sent_to_client = false;
    let mut close_sent_to_upstream = false;
    let mut relay_error: Option<WsRelayFailure> = None;

    loop {
        tokio::select! {
            msg = client.recv() => {
                match msg {
                    Some(Ok(WsMessage::Text(t))) => {
                        if !gateway_ws_text_frame_allowed(&db, &route, t.as_str()) {
                            let _ = client.send(WsMessage::Close(Some(AxumCloseFrame {code: 1008, reason: "Gateway policy changed".into()}))).await;
                            close_sent_to_client = true;
                            relay_error = Some(WsRelayFailure::Policy);
                            break;
                        }
                        let bytes = apply_model_mapping(axum::body::Bytes::from(t.to_string()), &route);
                        let text = String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| t.to_string());
                        if let Err(error) = upstream.send(tungstenite::Message::Text(text.into())).await {
                            relay_error = Some(WsRelayFailure::Upstream(format!("Failed to forward to upstream: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Binary(b))) => {
                        if !gateway_ws_frame_allowed(&db, &route) {
                            let _ = client.send(WsMessage::Close(Some(AxumCloseFrame {code: 1008, reason: "Gateway policy changed".into()}))).await;
                            close_sent_to_client = true;
                            relay_error = Some(WsRelayFailure::Policy);
                            break;
                        }
                        let bytes = apply_model_mapping(axum::body::Bytes::from(b.to_vec()), &route);
                        if let Err(error) = upstream.send(tungstenite::Message::Binary(bytes.to_vec().into())).await {
                            relay_error = Some(WsRelayFailure::Upstream(format!("Failed to forward to upstream: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Ping(p))) => {
                        if let Err(error) = upstream.send(tungstenite::Message::Ping(p.to_vec().into())).await {
                            relay_error = Some(WsRelayFailure::Upstream(format!("Failed to forward to upstream: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Pong(p))) => {
                        if let Err(error) = upstream.send(tungstenite::Message::Pong(p.to_vec().into())).await {
                            relay_error = Some(WsRelayFailure::Upstream(format!("Failed to forward to upstream: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(WsMessage::Close(frame))) => {
                        match upstream.send(tungstenite::Message::Close(axum_close_to_upstream(frame))).await {
                            Ok(()) => close_sent_to_upstream = true,
                            Err(error) => relay_error = Some(WsRelayFailure::Upstream(format!("Failed to forward close to upstream: {}", error))),
                        }
                        break;
                    }
                    None => break,
                    Some(Err(error)) => {
                        relay_error = Some(WsRelayFailure::Client(format!("Client WebSocket closed with error: {}", error)));
                        break;
                    }
                }
            }
            msg = upstream.next() => {
                match msg {
                    Some(Ok(tungstenite::Message::Text(t))) => {
                        if let Err(error) = client.send(WsMessage::Text(t.to_string().into())).await {
                            relay_error = Some(WsRelayFailure::Client(format!("Failed to deliver upstream message to client: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(tungstenite::Message::Binary(b))) => {
                        if let Err(error) = client.send(WsMessage::Binary(b.to_vec().into())).await {
                            relay_error = Some(WsRelayFailure::Client(format!("Failed to deliver upstream message to client: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(tungstenite::Message::Ping(p))) => {
                        if let Err(error) = client.send(WsMessage::Ping(p.to_vec().into())).await {
                            relay_error = Some(WsRelayFailure::Client(format!("Failed to deliver upstream message to client: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(tungstenite::Message::Pong(p))) => {
                        if let Err(error) = client.send(WsMessage::Pong(p.to_vec().into())).await {
                            relay_error = Some(WsRelayFailure::Client(format!("Failed to deliver upstream message to client: {}", error)));
                            break;
                        }
                    }
                    Some(Ok(tungstenite::Message::Close(frame))) => {
                        match client.send(WsMessage::Close(upstream_close_to_axum(frame))).await {
                            Ok(()) => close_sent_to_client = true,
                            Err(error) => relay_error = Some(WsRelayFailure::Client(format!("Failed to deliver close to client: {}", error))),
                        }
                        break;
                    }
                    Some(Ok(_)) => {}
                    None => break,
                    Some(Err(error)) => {
                        relay_error = Some(WsRelayFailure::Upstream(format!("Upstream WebSocket closed with error: {}", error)));
                        break;
                    }
                }
            }
        }
    }

    if !close_sent_to_client {
        let _ = client.close().await;
    }
    if !close_sent_to_upstream {
        let _ = upstream.close(None).await;
    }
    relay_error
}

fn extract_host(url: &str) -> Option<String> {
    url::Url::parse(url).ok().and_then(|url| {
        url.host_str().map(|host| {
            let host = if host.contains(':') {
                format!("[{}]", host)
            } else {
                host.to_string()
            };
            if let Some(port) = url.port() {
                format!("{}:{}", host, port)
            } else {
                host
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{
        api_key_supports_session_client, append_bounded_tail, apply_model_mapping,
        build_upstream_ws_request, collect_response_body_limited, decompress_limited,
        effective_session_cli_type, estimate_input_tokens, extract_error_message,
        has_billable_usage, is_codex_responses_request_path, is_count_tokens_path, record_usage,
        route_plan_with_codex_takeover_fallback, route_uses_bearer_auth, session_client_config_key,
        should_forward_response_header, strip_hop_by_hop_headers, HeaderMap, LogContext,
        RequestCancellationGuard, RequestOutcome, RouteExecution, SseModelNormalizingStream,
        StreamConsoleCtx, UpstreamAuthScheme, UsageTrackingStream,
        MAX_SSE_MODEL_NORMALIZATION_LINE_BYTES,
    };
    use crate::db::Database;
    use crate::models::{CreateApiKeyInput, CreateProviderInput, ProxySession};
    use crate::proxy::console::ConsoleEvent;
    use crate::proxy::usage_parser;
    use crate::shared_runtime::{RequestAuth, RoutePlan, CODEX_SESSION_TOKEN_SETTING_KEY};

    #[test]
    fn responses_rectifier_requires_a_bound_provider_opt_in() {
        let mut route = RouteExecution {
            upstream_url: "https://example.com/v1/responses".to_string(),
            real_api_key: None,
            api_key: None,
            client_profile: None,
            model_mapping: None,
            auth_scheme: None,
            log_ctx: None,
            provider: None,
            cli_type: None,
            user_agent: None,
            aliases: std::collections::BTreeMap::new(),
            transparent: false,
            gateway: None,
            inbound_style: None,
        };
        assert!(!super::responses_rectifier_enabled(&route));

        let db = Database::new_in_memory().unwrap();
        let input = serde_json::from_value::<CreateProviderInput>(serde_json::json!({
            "name": "Provider", "baseUrl": "https://example.com"
        }))
        .unwrap();
        route.provider = Some(db.provider_create(&input).unwrap());
        assert!(!super::responses_rectifier_enabled(&route));
        route.provider.as_mut().unwrap().responses_rectifier = true;
        assert!(super::responses_rectifier_enabled(&route));
        // The opt-in applies to HTTP Responses independently of CLI/type labels.
        route.transparent = true;
        assert!(super::responses_rectifier_enabled(&route));
    }

    #[test]
    fn response_header_filter_drops_hop_by_hop_headers() {
        for header in [
            "connection",
            "Connection",
            "keep-alive",
            "proxy-authenticate",
            "proxy-authorization",
            "te",
            "trailer",
            "transfer-encoding",
            "Transfer-Encoding",
            "upgrade",
            "content-length",
        ] {
            assert!(!should_forward_response_header(header), "{header}");
        }
    }

    #[test]
    fn response_header_filter_keeps_end_to_end_headers() {
        for header in ["content-type", "server", "x-request-id"] {
            assert!(should_forward_response_header(header), "{header}");
        }
    }

    #[test]
    fn request_header_filter_removes_connection_nominated_headers() {
        let mut headers = hyper::HeaderMap::new();
        headers.insert("connection", "keep-alive, x-local-hop".parse().unwrap());
        headers.insert("keep-alive", "timeout=5".parse().unwrap());
        headers.insert("x-local-hop", "remove-me".parse().unwrap());
        headers.insert("user-agent", "cc-client/1.0".parse().unwrap());

        strip_hop_by_hop_headers(&mut headers);

        assert!(!headers.contains_key("connection"));
        assert!(!headers.contains_key("keep-alive"));
        assert!(!headers.contains_key("x-local-hop"));
        assert_eq!(headers["user-agent"], "cc-client/1.0");
    }

    #[tokio::test]
    async fn dropping_inflight_request_guard_emits_cancelled_without_upstream_status() {
        let state = crate::proxy::build_proxy_state(std::sync::Arc::new(std::sync::Mutex::new(
            Database::new_in_memory().unwrap(),
        )))
        .unwrap();
        let mut rx = state.console_tx.subscribe();

        let guard = RequestCancellationGuard::new(
            state,
            "request-inflight",
            "POST",
            "/v1/messages",
            "https://example.com/v1/messages",
            Some("provider".to_string()),
            Some("key".to_string()),
            std::time::Instant::now(),
        );
        drop(guard);

        let event = tokio::time::timeout(std::time::Duration::from_millis(200), rx.recv())
            .await
            .expect("cancelled event should be emitted")
            .expect("cancelled event should be readable");
        match event {
            ConsoleEvent::Request { kind, status, .. } => {
                assert_eq!(kind, "cancelled");
                assert_eq!(status, None);
            }
            _ => panic!("expected request event"),
        }
    }

    fn guard_test_context(
        db: std::sync::Arc<std::sync::Mutex<Database>>,
        provider_id: &str,
        api_key_id: &str,
    ) -> LogContext {
        LogContext {
            db,
            session_token: "session-guard".to_string(),
            provider_id: provider_id.to_string(),
            api_key_id: api_key_id.to_string(),
            project_id: None,
            request_model: Some("guard-model".to_string()),
            upstream_request_model: Some("guard-model".to_string()),
            request_kind: None,
            request_id: "request-guard".to_string(),
            status_code: None,
            start_time: std::time::Instant::now(),
            path: "/v1/messages".to_string(),
            response_content_type: String::new(),
            first_token_ms: None,
            last_token_ms: None,
            last_chunk_ms: None,
            key_alias: None,
            provider_name: None,
            project_name: None,
        }
    }

    #[tokio::test]
    async fn dropping_an_armed_guard_with_log_context_writes_one_transport_error_row() {
        let (db, provider_id, api_key_id) = billing_db();
        let state = crate::proxy::build_proxy_state(db.clone()).unwrap();
        let mut guard = RequestCancellationGuard::new(
            state,
            "request-guard",
            "POST",
            "/v1/messages",
            "https://example.com/v1/messages",
            None,
            None,
            std::time::Instant::now(),
        );
        guard.set_log_ctx(Some(guard_test_context(
            db.clone(),
            &provider_id,
            &api_key_id,
        )));
        drop(guard);

        let db = db.lock().unwrap();
        let (outcome, status): (String, Option<i64>) = db
            .conn
            .query_row(
                "SELECT outcome, status_code FROM request_logs WHERE request_id = ?1",
                ["request-guard"],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        let count: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM request_logs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(outcome, "transport_error");
        assert_eq!(status, None);
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn disarmed_guard_does_not_write_a_transport_error_row() {
        let (db, provider_id, api_key_id) = billing_db();
        let state = crate::proxy::build_proxy_state(db.clone()).unwrap();
        let mut guard = RequestCancellationGuard::new(
            state,
            "request-guard",
            "POST",
            "/v1/messages",
            "https://example.com/v1/messages",
            None,
            None,
            std::time::Instant::now(),
        );
        guard.set_log_ctx(Some(guard_test_context(
            db.clone(),
            &provider_id,
            &api_key_id,
        )));
        guard.disarm();
        drop(guard);

        let count: i64 = db
            .lock()
            .unwrap()
            .conn
            .query_row("SELECT COUNT(*) FROM request_logs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn non_stream_response_collection_rejects_limit_overflow() {
        let stream = futures::stream::iter(vec![
            Ok::<_, reqwest::Error>(axum::body::Bytes::from_static(b"1234")),
            Ok::<_, reqwest::Error>(axum::body::Bytes::from_static(b"5678")),
        ]);

        let error = collect_response_body_limited(stream, 7).await.unwrap_err();
        assert!(error.contains("size limit"));
    }

    #[tokio::test]
    async fn sse_model_normalizer_falls_back_after_an_oversized_incomplete_line() {
        let oversized = vec![b'x'; MAX_SSE_MODEL_NORMALIZATION_LINE_BYTES + 1];
        let next_event =
            axum::body::Bytes::from_static(b"data: {\"object\":\"chat.completion.chunk\"}\n");
        let inner = futures::stream::iter(vec![
            Ok::<_, reqwest::Error>(axum::body::Bytes::from(oversized.clone())),
            Ok::<_, reqwest::Error>(next_event.clone()),
        ]);
        let mut stream = SseModelNormalizingStream::new(inner, Some("grok-4.5".to_string()));

        let first = futures::StreamExt::next(&mut stream)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.as_ref(), oversized.as_slice());

        let second = futures::StreamExt::next(&mut stream)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second, next_event);
    }

    #[test]
    fn decompression_and_detail_tail_are_bounded() {
        let compressed = gzip_compress(&vec![b'a'; 1024]);
        assert!(decompress_limited(&compressed, "gzip", 100).is_err());

        let mut tail = b"1234".to_vec();
        append_bounded_tail(&mut tail, b"56789", 6);
        assert_eq!(tail, b"456789");
    }

    #[test]
    fn gzip_brotli_and_zlib_deflate_captures_decode_with_limits() {
        let sample = b"transparent gateway";
        assert_eq!(
            decompress_limited(&gzip_compress(sample), "gzip", 1024).unwrap(),
            sample
        );
        assert_eq!(
            decompress_limited(&brotli_compress(sample), "br", 1024).unwrap(),
            sample
        );
        assert_eq!(
            decompress_limited(&zlib_compress(sample), "deflate", 1024).unwrap(),
            sample
        );

        let nested = brotli_compress(&gzip_compress(sample));
        assert_eq!(
            decompress_limited(&nested, "gzip, br", 1024).unwrap(),
            sample
        );
        assert!(decompress_limited(sample, "zstd", 1024).is_err());
    }

    #[test]
    fn codex_responses_paths_are_detected_for_takeover_fallback() {
        for path in [
            "/v1/responses",
            "/v1/responses?stream=true",
            "/responses",
            "/v1/responses/compact",
        ] {
            assert!(is_codex_responses_request_path(path), "{path}");
        }
        assert!(!is_codex_responses_request_path("/v1/chat/completions"));
        assert!(!is_codex_responses_request_path("/v1/models"));
    }

    #[test]
    fn legacy_empty_session_type_is_treated_as_codex_app_for_responses() {
        assert_eq!(
            effective_session_cli_type(None, "/v1/responses").as_deref(),
            Some("codex-app")
        );
        assert_eq!(
            effective_session_cli_type(Some(""), "/v1/responses").as_deref(),
            Some("codex-app")
        );
        assert_eq!(
            effective_session_cli_type(Some("claude_desktop"), "/v1/responses").as_deref(),
            Some("claude_desktop")
        );
        assert_eq!(effective_session_cli_type(None, "/v1/messages"), None);
    }

    fn route_for_auth(cli_type: Option<&str>, upstream_url: &str) -> RouteExecution {
        RouteExecution {
            upstream_url: upstream_url.to_string(),
            real_api_key: Some("sk-test".to_string()),
            api_key: None,
            client_profile: None,
            model_mapping: None,
            auth_scheme: None,
            log_ctx: None,
            provider: None,
            user_agent: None,
            cli_type: cli_type.map(str::to_string),
            aliases: Default::default(),
            transparent: false,
            gateway: None,
            inbound_style: None,
        }
    }

    fn route_for_auth_with_scheme(
        cli_type: Option<&str>,
        upstream_url: &str,
        auth_scheme: UpstreamAuthScheme,
    ) -> RouteExecution {
        RouteExecution {
            auth_scheme: Some(auth_scheme),
            ..route_for_auth(cli_type, upstream_url)
        }
    }

    #[test]
    fn claude_clients_use_x_api_key_even_for_custom_base_urls() {
        for cli_type in ["claude_code", "claude_desktop"] {
            let route = route_for_auth(Some(cli_type), "https://gateway.example.com/v1/messages");
            assert!(
                !route_uses_bearer_auth(&route, "/v1/messages"),
                "{cli_type} should use x-api-key"
            );
        }
    }

    #[test]
    fn codex_clients_use_bearer_even_for_non_openai_base_urls() {
        let route = route_for_auth(
            Some("codex-app"),
            "https://gateway.example.com/v1/responses",
        );
        assert!(route_uses_bearer_auth(&route, "/v1/responses"));

        let legacy_route = route_for_auth(None, "https://gateway.example.com/v1/responses");
        assert!(route_uses_bearer_auth(&legacy_route, "/v1/responses"));
    }

    #[test]
    fn codex_app_sessions_read_the_codex_client_config() {
        assert_eq!(session_client_config_key(Some("codex-app")), "codex");
        assert_eq!(session_client_config_key(Some("claude")), "claude_code");
        assert_eq!(
            session_client_config_key(Some("claude_desktop")),
            "claude_desktop"
        );
    }

    #[test]
    fn grok_uses_bearer_and_its_own_model_mapping() {
        let mut route = route_for_auth(Some("grok"), "https://gateway.example.com/v1/responses");
        route.model_mapping =
            Some(r#"{"codex":"codex-upstream","grok":"grok-upstream"}"#.to_string());

        assert!(route_uses_bearer_auth(&route, "/v1/responses"));
        let mapped = apply_model_mapping(
            axum::body::Bytes::from_static(br#"{"model":"grok-build"}"#),
            &route,
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&mapped).unwrap()["model"],
            "grok-upstream"
        );
    }

    #[test]
    fn grok_session_requires_a_grok_enabled_key() {
        let db = Database::new_in_memory().unwrap();
        let provider = db
            .provider_create(&CreateProviderInput {
                query_config: None,
                request_headers: None,
                wallet_balance_script: None,
                name: "grok-provider".to_string(),
                base_url: "https://api.x.ai/v1".to_string(),
                http_proxy: None,
                website: None,
                remark: None,
                token: None,
                icon: None,
                wallet_balance_type: None,
                wallet_balance_url: None,
                wallet_balance_path: None,
                wallet_balance_headers: None,
                wallet_balance_user_id: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                preset_id: None,
                default_key_config: None,
                request_adapter: None,
                responses_rectifier: None,
            })
            .unwrap();
        let grok_key = db
            .api_key_create(&CreateApiKeyInput {
                query_config: None,
                usage_script: None,
                provider_id: provider.id.clone(),
                alias: None,
                value: "xai-key".to_string(),
                types: Some(vec!["grok".to_string()]),
                priority: None,
                is_active: None,
                config: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                model_mapping: None,
                client_configs: None,
                ..Default::default()
            })
            .unwrap();
        let mut claude_key = grok_key.clone();
        claude_key.types = vec!["claude_code".to_string()];

        assert!(api_key_supports_session_client(&grok_key, Some("grok")));
        assert!(!api_key_supports_session_client(&claude_key, Some("grok")));
    }

    #[test]
    fn client_auth_scheme_override_wins_over_default() {
        let claude_route = route_for_auth_with_scheme(
            Some("claude_code"),
            "https://gateway.example.com/v1/messages",
            UpstreamAuthScheme::Bearer,
        );
        assert!(route_uses_bearer_auth(&claude_route, "/v1/messages"));

        let codex_route = route_for_auth_with_scheme(
            Some("codex-app"),
            "https://gateway.example.com/v1/responses",
            UpstreamAuthScheme::XApiKey,
        );
        assert!(!route_uses_bearer_auth(&codex_route, "/v1/responses"));
    }

    #[test]
    fn websocket_handshake_preserves_client_metadata_and_replaces_auth() {
        let route = route_for_auth(Some("codex-app"), "https://gateway.example.com/v1/realtime");
        let mut headers = hyper::HeaderMap::new();
        headers.insert(
            "authorization",
            "Bearer session-local-token".parse().unwrap(),
        );
        headers.insert("user-agent", "codex-cli/9.9".parse().unwrap());
        headers.insert("origin", "https://desktop.local".parse().unwrap());
        headers.insert(
            "sec-websocket-protocol",
            "realtime, openai-insecure-api-key".parse().unwrap(),
        );
        headers.insert(
            "sec-websocket-key",
            "dGhlIHNhbXBsZSBub25jZQ==".parse().unwrap(),
        );
        headers.insert("openai-beta", "realtime=v1".parse().unwrap());
        headers.insert("connection", "Upgrade, x-local-hop".parse().unwrap());
        headers.insert("x-local-hop", "remove-me".parse().unwrap());

        let request = build_upstream_ws_request(
            "wss://gateway.example.com/v1/realtime",
            &headers,
            &route,
            "/v1/realtime",
        )
        .unwrap();

        assert_eq!(request.headers()["host"], "gateway.example.com");
        assert_eq!(request.headers()["user-agent"], "codex-cli/9.9");
        assert_eq!(request.headers()["origin"], "https://desktop.local");
        assert_eq!(request.headers()["openai-beta"], "realtime=v1");
        assert_eq!(
            request.headers()["sec-websocket-protocol"],
            "realtime, openai-insecure-api-key"
        );
        assert_eq!(request.headers()["authorization"], "Bearer sk-test");
        assert!(!request.headers().contains_key("x-api-key"));
        assert!(!request.headers().contains_key("x-local-hop"));
        assert_ne!(
            request.headers()["sec-websocket-key"],
            headers["sec-websocket-key"]
        );
    }

    #[test]
    fn websocket_handshake_applies_chosen_user_agent() {
        let mut route =
            route_for_auth(Some("codex-app"), "https://gateway.example.com/v1/realtime");
        route.user_agent = Some("custom-client/1.0".to_string());
        let mut headers = hyper::HeaderMap::new();
        headers.append("user-agent", "original/1.0".parse().unwrap());
        headers.append("user-agent", "second/1.0".parse().unwrap());
        let request = build_upstream_ws_request(
            "wss://gateway.example.com/v1/realtime",
            &headers,
            &route,
            "/v1/realtime",
        )
        .unwrap();
        assert_eq!(request.headers()["user-agent"], "custom-client/1.0");
        assert_eq!(request.headers().get_all("user-agent").iter().count(), 1);
    }

    #[test]
    fn websocket_handshake_honors_x_api_key_and_no_auth_overrides() {
        let incoming = hyper::HeaderMap::new();
        let x_api_route = route_for_auth_with_scheme(
            Some("codex-app"),
            "https://gateway.example.com/v1/realtime",
            UpstreamAuthScheme::XApiKey,
        );
        let x_api_request = build_upstream_ws_request(
            "wss://gateway.example.com/v1/realtime",
            &incoming,
            &x_api_route,
            "/v1/realtime",
        )
        .unwrap();
        assert_eq!(x_api_request.headers()["x-api-key"], "sk-test");
        assert!(!x_api_request.headers().contains_key("authorization"));

        let no_auth_route = route_for_auth_with_scheme(
            Some("codex-app"),
            "https://gateway.example.com/v1/realtime",
            UpstreamAuthScheme::None,
        );
        let no_auth_request = build_upstream_ws_request(
            "wss://gateway.example.com/v1/realtime",
            &incoming,
            &no_auth_route,
            "/v1/realtime",
        )
        .unwrap();
        assert!(!no_auth_request.headers().contains_key("x-api-key"));
        assert!(!no_auth_request.headers().contains_key("authorization"));
    }

    #[test]
    fn request_outcome_classifies_status_codes() {
        assert_eq!(RequestOutcome::from_status(200), RequestOutcome::Success);
        assert_eq!(RequestOutcome::from_status(204), RequestOutcome::Success);
        assert_eq!(
            RequestOutcome::from_status(401),
            RequestOutcome::ClientError
        );
        assert_eq!(
            RequestOutcome::from_status(429),
            RequestOutcome::ClientError
        );
        assert_eq!(
            RequestOutcome::from_status(500),
            RequestOutcome::UpstreamError
        );
        assert_eq!(
            RequestOutcome::from_status(502),
            RequestOutcome::UpstreamError
        );
        // 3xx should never reach the recorder, but must not be mistaken for success.
        assert_eq!(
            RequestOutcome::from_status(302),
            RequestOutcome::UpstreamError
        );
    }

    #[test]
    fn extract_error_message_reads_nested_anthropic_shape() {
        let body = r#"{"type":"error","error":{"type":"rate_limit_error","message":"Rate limit exceeded"}}"#;
        assert_eq!(
            extract_error_message(body).as_deref(),
            Some("Rate limit exceeded")
        );
    }

    #[test]
    fn extract_error_message_reads_flat_message_shape() {
        let body = r#"{"message":"upstream unavailable"}"#;
        assert_eq!(
            extract_error_message(body).as_deref(),
            Some("upstream unavailable")
        );
    }

    #[test]
    fn extract_error_message_falls_back_to_raw_text() {
        assert_eq!(
            extract_error_message("502 Bad Gateway").as_deref(),
            Some("502 Bad Gateway")
        );
        assert_eq!(extract_error_message("   "), None);
    }

    #[test]
    fn extract_error_message_truncates_long_bodies_on_char_boundaries() {
        // Multi-byte content must not be cut mid-character.
        let body = "错误".repeat(2000);
        let extracted = extract_error_message(&body).unwrap();
        assert!(extracted.len() <= super::MAX_ERROR_MESSAGE_BYTES + 4);
        assert!(extracted.ends_with('…'));
        // Round-trips as valid UTF-8 by construction; this asserts we did not
        // slice a multi-byte sequence in half.
        assert!(std::str::from_utf8(extracted.as_bytes()).is_ok());
    }

    #[test]
    fn cache_only_usage_is_billable_for_request_logs() {
        let usage = usage_parser::TokenUsage {
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 42,
            cache_creation_tokens: 0,
        };

        assert!(has_billable_usage(&usage));
    }

    #[test]
    fn codex_responses_provider_auth_uses_saved_takeover_session() {
        let db = Database::new_in_memory().unwrap();
        let session_token = "session-fixed-codex";
        db.settings_set_value(CODEX_SESSION_TOKEN_SETTING_KEY, session_token)
            .unwrap();
        db.proxy_session_create(&ProxySession {
            session_token: session_token.to_string(),
            provider_id: "provider".to_string(),
            api_key_id: "key".to_string(),
            client_profile_id: None,
            project_id: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            session_kind: "desktop".to_string(),
            last_seen_at: chrono::Utc::now().to_rfc3339(),
            expires_at: None,
            revoked_at: None,
            revoked_reason: None,
            cli_type: Some("codex-app".to_string()),
            display_name: None,
            is_active: true,
            connection_config: None,
        })
        .unwrap();

        assert_eq!(
            route_plan_with_codex_takeover_fallback(
                &db,
                "/v1/responses",
                &RequestAuth::ProviderCredential,
            ),
            RoutePlan::ExplicitSession {
                session_token: session_token.to_string()
            }
        );
        assert_eq!(
            route_plan_with_codex_takeover_fallback(
                &db,
                "/v1/models",
                &RequestAuth::ProviderCredential,
            ),
            RoutePlan::PassThrough
        );
    }

    #[test]
    fn record_usage_persists_request_model_when_response_model_missing() {
        let raw_db = Database::new_in_memory().unwrap();
        let provider = raw_db
            .provider_create(&CreateProviderInput {
                query_config: None,
                request_headers: None,
                wallet_balance_script: None,
                name: "codex-provider".to_string(),
                base_url: "https://example.com/v1".to_string(),
                http_proxy: None,
                website: None,
                remark: None,
                token: None,
                icon: None,
                wallet_balance_type: None,
                wallet_balance_url: None,
                wallet_balance_path: None,
                wallet_balance_headers: None,
                wallet_balance_user_id: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                preset_id: None,
                default_key_config: None,
                request_adapter: None,
                responses_rectifier: None,
            })
            .unwrap();
        let api_key = raw_db
            .api_key_create(&CreateApiKeyInput {
                query_config: None,
                usage_script: None,
                provider_id: provider.id.clone(),
                alias: Some("codex-key".to_string()),
                value: "sk-test".to_string(),
                types: Some(vec!["codex".to_string()]),
                priority: None,
                is_active: None,
                config: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                model_mapping: None,
                client_configs: None,
                ..Default::default()
            })
            .unwrap();
        let db = std::sync::Arc::new(std::sync::Mutex::new(raw_db));
        let ctx = LogContext {
            db: db.clone(),
            session_token: "session-codex".to_string(),
            provider_id: provider.id.clone(),
            api_key_id: api_key.id.clone(),
            project_id: None,
            request_model: Some("gpt-5.5".to_string()),
            upstream_request_model: Some("gpt-5.5".to_string()),
            request_kind: None,
            request_id: "test-request-id".to_string(),
            status_code: Some(200),
            start_time: std::time::Instant::now(),
            path: "/v1/responses".to_string(),
            response_content_type: "text/event-stream".to_string(),
            first_token_ms: None,
            last_token_ms: None,
            last_chunk_ms: None,
            key_alias: Some("codex-key".to_string()),
            provider_name: Some("codex-provider".to_string()),
            project_name: None,
        };
        let usage = crate::proxy::usage_parser::TokenUsage {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
        };

        record_usage(&ctx, &usage, None, true, RequestOutcome::Success, None);

        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].model.as_deref(), Some("gpt-5.5"));
        assert_eq!(rows[0].request_model.as_deref(), Some("gpt-5.5"));
        assert_eq!(rows[0].upstream_request_model.as_deref(), Some("gpt-5.5"));
        assert_eq!(rows[0].response_model, None);
        assert_eq!(rows[0].input_tokens, 1_000_000);
        assert_eq!(rows[0].output_tokens, 1_000_000);
        // The row carries the proxy request id so it can be joined with the
        // console events and audit summary for the same request.
        assert_eq!(rows[0].request_id.as_deref(), Some("test-request-id"));

        let mut transport_ctx = ctx.clone();
        transport_ctx.status_code = None;
        record_usage(
            &transport_ctx,
            &crate::proxy::usage_parser::TokenUsage::default(),
            None,
            false,
            RequestOutcome::TransportError,
            Some("connection timed out".to_string()),
        );
        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        let transport = rows
            .iter()
            .find(|row| row.outcome.as_deref() == Some("transport_error"))
            .expect("transport failure persisted");
        assert_eq!(transport.status_code, None);
        assert_eq!(
            transport.error_message.as_deref(),
            Some("connection timed out")
        );
    }

    // ---- Streaming usage recording (Claude) regression tests ----

    fn claude_sse_sample() -> String {
        // Minimal Claude streaming response: input tokens in message_start,
        // output tokens in message_delta. Includes CJK text to exercise
        // multibyte UTF-8 handling.
        concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-3-5-sonnet\",\"usage\":{\"input_tokens\":1234,\"cache_read_input_tokens\":0,\"cache_creation_input_tokens\":0}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"你好，世界🌏\"}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":567}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        )
        .to_string()
    }

    fn gzip_compress(data: &[u8]) -> Vec<u8> {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn brotli_compress(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut output = Vec::new();
        {
            let mut writer = brotli::CompressorWriter::new(&mut output, 4096, 5, 22);
            writer.write_all(data).unwrap();
        }
        output
    }

    fn zlib_compress(data: &[u8]) -> Vec<u8> {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    /// Split a byte slice into chunks of `size` bytes — deliberately ignores
    /// UTF-8 boundaries so multibyte codepoints get cut across chunks.
    fn chunk_bytes(data: &[u8], size: usize) -> Vec<axum::body::Bytes> {
        data.chunks(size)
            .map(|c| axum::body::Bytes::copy_from_slice(c))
            .collect()
    }

    fn streaming_log_ctx(
        db: &std::sync::Arc<std::sync::Mutex<Database>>,
        provider_id: &str,
        api_key_id: &str,
    ) -> LogContext {
        LogContext {
            db: db.clone(),
            session_token: "session-claude".to_string(),
            provider_id: provider_id.to_string(),
            api_key_id: api_key_id.to_string(),
            project_id: None,
            request_model: Some("claude-3-5-sonnet".to_string()),
            upstream_request_model: Some("claude-3-5-sonnet".to_string()),
            request_kind: None,
            request_id: "test-request-id".to_string(),
            status_code: Some(200),
            start_time: std::time::Instant::now(),
            path: "/v1/messages".to_string(),
            response_content_type: "text/event-stream".to_string(),
            first_token_ms: None,
            last_token_ms: None,
            last_chunk_ms: None,
            key_alias: Some("claude-key".to_string()),
            provider_name: Some("claude-provider".to_string()),
            project_name: None,
        }
    }

    async fn drive_stream(chunks: Vec<axum::body::Bytes>, content_encoding: &str, ctx: LogContext) {
        let inner = futures::stream::iter(
            chunks
                .into_iter()
                .map(Ok::<_, reqwest::Error>)
                .collect::<Vec<_>>(),
        );
        let mut stream = UsageTrackingStream {
            inner,
            accumulator: usage_parser::StreamUsageAccumulator::new(),
            log_ctx: Some(ctx),
            console_ctx: None,
            finished: false,
            content_encoding: content_encoding.to_string(),
            detail_capture: false,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: None,
        };
        // Drain to completion so the stream-end recording path runs.
        while futures::StreamExt::next(&mut stream).await.is_some() {}
    }

    async fn drive_detail_stream(
        chunks: Vec<axum::body::Bytes>,
        content_encoding: &str,
        state: std::sync::Arc<crate::proxy::ProxyState>,
        resp_headers: hyper::HeaderMap,
    ) -> crate::proxy::console::ConsoleEvent {
        let mut rx = state.console_tx.subscribe();
        let inner = futures::stream::iter(
            chunks
                .into_iter()
                .map(Ok::<_, reqwest::Error>)
                .collect::<Vec<_>>(),
        );
        let mut stream = UsageTrackingStream {
            inner,
            accumulator: usage_parser::StreamUsageAccumulator::new(),
            log_ctx: None,
            console_ctx: Some(StreamConsoleCtx {
                state: state.clone(),
                request_id: "request-test".to_string(),
                method: "POST".to_string(),
                path: "/v1/messages".to_string(),
                upstream_url: "https://example.com/v1/messages".to_string(),
                start_time: std::time::Instant::now(),
                status: 200,
                provider_name: Some("claude-provider".to_string()),
                key_alias: Some("claude-key".to_string()),
                request_headers: hyper::HeaderMap::new(),
                request_body: br#"{"model":"claude-3-5-sonnet"}"#.to_vec(),
                response_headers: resp_headers,
            }),
            finished: false,
            content_encoding: content_encoding.to_string(),
            detail_capture: true,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: None,
        };
        while futures::StreamExt::next(&mut stream).await.is_some() {}
        tokio::time::timeout(std::time::Duration::from_millis(200), rx.recv())
            .await
            .expect("console event should be emitted")
            .expect("console event should be readable")
    }

    /// Returns (db, provider_id, api_key_id) with a real provider+key so the
    /// request_logs foreign keys resolve.
    fn billing_db() -> (std::sync::Arc<std::sync::Mutex<Database>>, String, String) {
        let raw_db = Database::new_in_memory().unwrap();
        let provider = raw_db
            .provider_create(&CreateProviderInput {
                query_config: None,
                request_headers: None,
                wallet_balance_script: None,
                name: "claude-provider".to_string(),
                base_url: "https://example.com".to_string(),
                http_proxy: None,
                website: None,
                remark: None,
                token: None,
                icon: None,
                wallet_balance_type: None,
                wallet_balance_url: None,
                wallet_balance_path: None,
                wallet_balance_headers: None,
                wallet_balance_user_id: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                preset_id: None,
                default_key_config: None,
                request_adapter: None,
                responses_rectifier: None,
            })
            .unwrap();
        let api_key = raw_db
            .api_key_create(&CreateApiKeyInput {
                query_config: None,
                usage_script: None,
                provider_id: provider.id.clone(),
                alias: Some("claude-key".to_string()),
                value: "sk-test".to_string(),
                types: Some(vec!["claude".to_string()]),
                priority: None,
                is_active: None,
                config: None,
                usage_type: None,
                usage_url: None,
                usage_path: None,
                usage_headers: None,
                model_mapping: None,
                client_configs: None,
                ..Default::default()
            })
            .unwrap();
        let provider_id = provider.id.clone();
        let api_key_id = api_key.id.clone();
        (
            std::sync::Arc::new(std::sync::Mutex::new(raw_db)),
            provider_id,
            api_key_id,
        )
    }

    #[tokio::test]
    async fn streaming_first_token_waits_for_content_and_is_persisted_once() {
        use futures::StreamExt as _;
        let (db, provider_id, api_key_id) = billing_db();
        let mut ctx = streaming_log_ctx(&db, &provider_id, &api_key_id);
        ctx.start_time = std::time::Instant::now() - std::time::Duration::from_secs(2);
        let chunks = [
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":100}}}\n\n: ping\n\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"hello\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"text\":\"world\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":50}}\n\n",
        ];
        let mut stream = UsageTrackingStream {
            inner: futures::stream::iter(chunks.into_iter().map(|chunk| {
                Ok::<_, reqwest::Error>(axum::body::Bytes::from_static(chunk.as_bytes()))
            })),
            accumulator: usage_parser::StreamUsageAccumulator::new(),
            log_ctx: Some(ctx),
            console_ctx: None,
            finished: false,
            content_encoding: String::new(),
            detail_capture: false,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: None,
        };
        stream.next().await.unwrap().unwrap();
        assert_eq!(stream.log_ctx.as_ref().unwrap().first_token_ms, None);
        stream.next().await.unwrap().unwrap();
        let first = stream.log_ctx.as_ref().unwrap().first_token_ms.unwrap();
        assert!(first >= 2_000);
        // Advance the request clock without sleeping: two seconds of output,
        // then twenty seconds of trailing usage/connection wait.
        stream.log_ctx.as_mut().unwrap().start_time -= std::time::Duration::from_secs(2);
        stream.next().await.unwrap().unwrap();
        let last = stream.log_ctx.as_ref().unwrap().last_token_ms.unwrap();
        assert!(last >= first + 2_000);
        stream.log_ctx.as_mut().unwrap().start_time -= std::time::Duration::from_secs(20);
        while stream.next().await.is_some() {}
        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows[0].first_token_ms, Some(first));
        assert_eq!(rows[0].last_token_ms, Some(last));
        assert!(rows[0].latency_ms.unwrap() >= last + 20_000);
        assert!(rows[0].latency_ms.unwrap() >= first);
        assert_eq!(rows[0].output_tokens, 50);
    }

    #[tokio::test]
    async fn final_sse_line_uses_byte_arrival_time_even_when_flushed_at_eof() {
        use futures::StreamExt as _;
        let (db, provider_id, api_key_id) = billing_db();
        let mut ctx = streaming_log_ctx(&db, &provider_id, &api_key_id);
        ctx.start_time -= std::time::Duration::from_secs(2);
        let chunks = [
            "data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"last\"}}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":50}}",
        ];
        let mut stream = UsageTrackingStream {
            inner: futures::stream::iter(chunks.into_iter().map(|chunk| {
                Ok::<_, reqwest::Error>(axum::body::Bytes::from_static(chunk.as_bytes()))
            })),
            accumulator: usage_parser::StreamUsageAccumulator::new(),
            log_ctx: Some(ctx),
            console_ctx: None,
            finished: false,
            content_encoding: String::new(),
            detail_capture: false,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: None,
        };
        stream.next().await.unwrap().unwrap();
        let first = stream.log_ctx.as_ref().unwrap().first_token_ms.unwrap();
        stream.log_ctx.as_mut().unwrap().start_time -= std::time::Duration::from_secs(2);
        stream.next().await.unwrap().unwrap();
        let last_arrival = stream.log_ctx.as_ref().unwrap().last_chunk_ms.unwrap();
        stream.log_ctx.as_mut().unwrap().start_time -= std::time::Duration::from_secs(20);
        assert!(stream.next().await.is_none());
        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows[0].first_token_ms, Some(first));
        assert_eq!(rows[0].last_token_ms, Some(last_arrival));
        assert!(last_arrival >= first + 2_000);
        assert!(rows[0].latency_ms.unwrap() >= last_arrival + 20_000);
        assert_eq!(rows[0].output_tokens, 50);
    }

    #[tokio::test]
    async fn single_burst_sse_has_no_measurable_generation_speed() {
        let (db, provider_id, api_key_id) = billing_db();
        drive_stream(
            vec![axum::body::Bytes::from(claude_sse_sample())],
            "",
            streaming_log_ctx(&db, &provider_id, &api_key_id),
        )
        .await;
        let db = db.lock().unwrap();
        let rows = db.request_log_list_all().unwrap();
        assert!(rows[0].first_token_ms.is_some());
        assert_eq!(rows[0].first_token_ms, rows[0].last_token_ms);
        assert_eq!(
            db.request_log_get_statistics("all")
                .unwrap()
                .summary
                .avg_output_tokens_per_second,
            None
        );
    }

    #[tokio::test]
    async fn streaming_records_usage_for_plain_sse_split_across_utf8_boundaries() {
        let (db, provider_id, api_key_id) = billing_db();
        let sample = claude_sse_sample();
        // 3-byte chunks slice through the multibyte CJK/emoji codepoints.
        let chunks = chunk_bytes(sample.as_bytes(), 3);
        drive_stream(
            chunks,
            "",
            streaming_log_ctx(&db, &provider_id, &api_key_id),
        )
        .await;

        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows.len(), 1, "expected one billed row");
        assert_eq!(rows[0].input_tokens, 1234);
        assert_eq!(rows[0].output_tokens, 567);
        assert!(rows[0].first_token_ms.is_some());
    }

    #[tokio::test]
    async fn streaming_records_usage_for_gzip_encoded_sse() {
        let (db, provider_id, api_key_id) = billing_db();
        let sample = claude_sse_sample();
        let compressed = gzip_compress(sample.as_bytes());
        let chunks = chunk_bytes(&compressed, 5);
        drive_stream(
            chunks,
            "gzip",
            streaming_log_ctx(&db, &provider_id, &api_key_id),
        )
        .await;

        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows.len(), 1, "expected one billed row from gzip stream");
        assert_eq!(rows[0].input_tokens, 1234);
        assert_eq!(rows[0].output_tokens, 567);
        assert_eq!(rows[0].last_token_ms, None);
        assert_eq!(
            rows[0].first_token_ms, None,
            "buffered decode has no live timing"
        );
    }

    #[tokio::test]
    async fn dropping_stream_records_partial_usage_and_emits_cancelled() {
        use futures::StreamExt as _;

        let (db, provider_id, api_key_id) = billing_db();
        let state = crate::proxy::build_proxy_state(db.clone()).unwrap();
        let mut rx = state.console_tx.subscribe();
        let chunk = axum::body::Bytes::from_static(
            b"data:{\"type\":\"message_start\",\"message\":{\"model\":\"claude-3-5-sonnet\",\"usage\":{\"input_tokens\":321}}}\n\n",
        );
        let inner = futures::stream::iter(vec![Ok::<_, reqwest::Error>(chunk)])
            .chain(futures::stream::pending());
        let mut stream = UsageTrackingStream {
            inner,
            accumulator: usage_parser::StreamUsageAccumulator::new(),
            log_ctx: Some(streaming_log_ctx(&db, &provider_id, &api_key_id)),
            console_ctx: Some(StreamConsoleCtx {
                state: state.clone(),
                request_id: "request-cancelled".to_string(),
                method: "POST".to_string(),
                path: "/v1/messages".to_string(),
                upstream_url: "https://example.com/v1/messages".to_string(),
                start_time: std::time::Instant::now(),
                status: 200,
                provider_name: Some("claude-provider".to_string()),
                key_alias: Some("claude-key".to_string()),
                request_headers: hyper::HeaderMap::new(),
                request_body: Vec::new(),
                response_headers: hyper::HeaderMap::new(),
            }),
            finished: false,
            content_encoding: String::new(),
            detail_capture: false,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: Some(
                state
                    .try_acquire_request_permits(Some("session-cancelled"))
                    .unwrap(),
            ),
        };

        assert!(futures::StreamExt::next(&mut stream).await.is_some());
        drop(stream);

        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].input_tokens, 321);
        assert_eq!(rows[0].outcome.as_deref(), Some("transport_error"));
        assert_eq!(
            rows[0].error_message.as_deref(),
            Some("Client disconnected before stream completion")
        );
        let event = tokio::time::timeout(std::time::Duration::from_millis(200), rx.recv())
            .await
            .expect("cancelled event should be emitted")
            .expect("cancelled event should be readable");
        match event {
            ConsoleEvent::Request {
                kind,
                request_id,
                message,
                ..
            } => {
                assert_eq!(kind, "cancelled");
                assert_eq!(request_id.as_deref(), Some("request-cancelled"));
                assert_eq!(message.as_deref(), Some("client disconnected"));
            }
            _ => panic!("expected request event"),
        }
        assert!(state
            .try_acquire_request_permits(Some("session-cancelled"))
            .is_ok());
    }

    #[tokio::test]
    async fn streaming_detail_mode_emits_response_headers_and_decoded_body() {
        let state = crate::proxy::build_proxy_state(std::sync::Arc::new(std::sync::Mutex::new(
            Database::new_in_memory().unwrap(),
        )))
        .unwrap();
        state
            .detail_mode
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let sample = claude_sse_sample();
        let compressed = gzip_compress(sample.as_bytes());
        let mut resp_headers = hyper::HeaderMap::new();
        resp_headers.insert("content-type", "text/event-stream".parse().unwrap());
        resp_headers.insert("content-encoding", "gzip".parse().unwrap());

        let event =
            drive_detail_stream(chunk_bytes(&compressed, 5), "gzip", state, resp_headers).await;

        match event {
            ConsoleEvent::Request {
                response_headers,
                response_body,
                ..
            } => {
                let headers = response_headers.expect("response headers should be present");
                assert!(headers.iter().any(|h| h == "content-encoding: gzip"));
                let body = response_body.expect("response body should be present");
                assert!(!body.contains("message_start"));
                assert!(body.contains("你好，世界"));
            }
            _ => panic!("expected request event"),
        }
    }
    #[test]
    fn count_tokens_paths_are_recognized_with_prefixes_and_queries() {
        assert!(is_count_tokens_path("/v1/messages/count_tokens"));
        assert!(is_count_tokens_path(
            "/claude-desktop/v1/messages/count_tokens?beta=true"
        ));
        assert!(is_count_tokens_path("/claude/v1/messages/count_tokens/"));
        assert!(!is_count_tokens_path("/v1/messages"));
        assert!(!is_count_tokens_path("/v1/messages/count_tokens_extra"));
    }

    #[test]
    fn token_estimate_counts_wide_characters_as_one_token() {
        let ascii = serde_json::json!({"messages": [{"content": "abcdefgh"}]});
        let wide = serde_json::json!({"messages": [{"content": "中文内容"}]});
        let ascii_tokens = estimate_input_tokens(&ascii).unwrap();
        let wide_tokens = estimate_input_tokens(&wide).unwrap();
        assert!(ascii_tokens < wide_tokens);
        assert!(estimate_input_tokens(&serde_json::json!({})).is_none());
    }

    #[tokio::test]
    async fn pass_through_stream_without_log_context_is_reported_as_ok() {
        let state = crate::proxy::build_proxy_state(std::sync::Arc::new(std::sync::Mutex::new(
            Database::new_in_memory().unwrap(),
        )))
        .unwrap();
        let chunks = vec![axum::body::Bytes::from_static(
            b"data: {\"type\":\"message_start\",\"message\":{\"model\":\"m\",\"usage\":{\"input_tokens\":1}}}\n\n\
              data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n\
              data: {\"type\":\"message_stop\"}\n\n",
        )];
        let event = drive_detail_stream(chunks, "", state, hyper::HeaderMap::new()).await;

        match event {
            ConsoleEvent::Request { kind, status, .. } => {
                assert_eq!(kind, "ok");
                assert_eq!(status, Some(200));
            }
            _ => panic!("expected request event"),
        }
    }

    #[test]
    fn record_usage_persists_distinct_upstream_and_response_models_and_normalizes_blanks() {
        let (db, provider_id, api_key_id) = billing_db();
        let mut ctx = guard_test_context(db.clone(), &provider_id, &api_key_id);
        ctx.request_model = Some("claude-sonnet-4-5".to_string());
        ctx.upstream_request_model = Some("  vendor/claude-sonnet-mapped  ".to_string());

        let usage = crate::proxy::usage_parser::TokenUsage {
            input_tokens: 10,
            output_tokens: 20,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
        };
        record_usage(
            &ctx,
            &usage,
            Some("  claude-sonnet-4-5-20250929  "),
            false,
            RequestOutcome::Success,
            None,
        );

        ctx.request_model = Some("   ".to_string());
        ctx.upstream_request_model = Some("  upstream-only-model  ".to_string());
        record_usage(
            &ctx,
            &usage,
            Some("   "),
            false,
            RequestOutcome::Success,
            None,
        );

        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].request_model.as_deref(), Some("claude-sonnet-4-5"));
        assert_eq!(
            rows[0].upstream_request_model.as_deref(),
            Some("vendor/claude-sonnet-mapped")
        );
        assert_eq!(
            rows[0].response_model.as_deref(),
            Some("claude-sonnet-4-5-20250929")
        );
        assert_eq!(rows[0].model.as_deref(), Some("claude-sonnet-4-5-20250929"));

        assert_eq!(rows[1].request_model, None);
        assert_eq!(
            rows[1].upstream_request_model.as_deref(),
            Some("upstream-only-model")
        );
        assert_eq!(rows[1].response_model, None);
        assert_eq!(rows[1].model.as_deref(), Some("upstream-only-model"));
    }

    #[tokio::test]
    async fn sse_normalizer_wrapping_usage_tracking_does_not_pollute_response_model() {
        let (db, provider_id, api_key_id) = billing_db();
        let mut ctx = streaming_log_ctx(&db, &provider_id, &api_key_id);
        ctx.request_model = Some("grok-4.5".to_string());
        ctx.upstream_request_model = Some("grok-4.5".to_string());

        let chunks = vec![axum::body::Bytes::from_static(
            b"data: {\"object\":\"chat.completion.chunk\",\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\n\
              data:[DONE]\n\n",
        )];
        let inner = futures::stream::iter(
            chunks
                .into_iter()
                .map(Ok::<_, reqwest::Error>)
                .collect::<Vec<_>>(),
        );
        let tracking = UsageTrackingStream {
            inner,
            accumulator: usage_parser::StreamUsageAccumulator::new(),
            log_ctx: Some(ctx),
            console_ctx: None,
            finished: false,
            content_encoding: String::new(),
            detail_capture: false,
            capture_buffer: Vec::new(),
            capture_truncated: false,
            _request_permits: None,
        };
        let mut outgoing = SseModelNormalizingStream::new(tracking, Some("grok-4.5".to_string()));
        let mut collected = Vec::new();
        while let Some(chunk) = futures::StreamExt::next(&mut outgoing).await {
            collected.extend_from_slice(&chunk.unwrap());
        }
        let text = String::from_utf8(collected).unwrap();
        assert!(text.contains("\"model\":\"grok-4.5\""));

        let rows = db.lock().unwrap().request_log_list_all().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].upstream_request_model.as_deref(), Some("grok-4.5"));
        assert_eq!(rows[0].response_model, None);
        assert_eq!(rows[0].model.as_deref(), Some("grok-4.5"));
    }

    #[test]
    fn codex_backend_prefix_strips_only_exact_segment() {
        assert_eq!(
            super::strip_codex_backend_prefix("/backend-api/codex/responses"),
            Some("/responses")
        );
        assert_eq!(
            super::strip_codex_backend_prefix("/backend-api/codex/models?client_version=0.179.0"),
            Some("/models?client_version=0.179.0")
        );
        assert_eq!(
            super::strip_codex_backend_prefix("/backend-api/codex"),
            Some("/")
        );
        assert_eq!(
            super::strip_codex_backend_prefix("/backend-api/codex2/responses"),
            None
        );
        assert_eq!(super::strip_codex_backend_prefix("/v1/responses"), None);
    }

    #[test]
    fn codex_official_upstream_url_selects_chatgpt_or_openai_api() {
        let mut chatgpt_headers = HeaderMap::new();
        chatgpt_headers.insert("authorization", "Bearer eyJhbGciOi...".parse().unwrap());
        chatgpt_headers.insert("chatgpt-account-id", "acct-123".parse().unwrap());
        assert_eq!(
            super::codex_official_upstream_url(&chatgpt_headers, "/responses"),
            "https://chatgpt.com/backend-api/codex/responses"
        );

        let mut api_headers = HeaderMap::new();
        api_headers.insert("authorization", "Bearer sk-openai-test".parse().unwrap());
        assert_eq!(
            super::codex_official_upstream_url(&api_headers, "/responses"),
            "https://api.openai.com/v1/responses"
        );
    }

    #[test]
    fn strip_chatgpt_identity_headers_removes_all_account_headers() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer secret".parse().unwrap());
        headers.insert("chatgpt-account-id", "acct-123".parse().unwrap());
        headers.insert("cookie", "session=abc".parse().unwrap());
        headers.insert("x-codex-turn-state", "state".parse().unwrap());
        headers.insert("openai-organization", "org-1".parse().unwrap());
        headers.insert("openai-project", "proj-1".parse().unwrap());
        headers.insert(
            "x-openai-internal-codex-responses-lite",
            "1".parse().unwrap(),
        );
        headers.insert("content-type", "application/json".parse().unwrap());

        super::strip_chatgpt_identity_headers(&mut headers);

        assert!(!headers.contains_key("authorization"));
        assert!(!headers.contains_key("chatgpt-account-id"));
        assert!(!headers.contains_key("cookie"));
        assert!(!headers.contains_key("x-codex-turn-state"));
        assert!(!headers.contains_key("openai-organization"));
        assert!(!headers.contains_key("openai-project"));
        assert!(!headers.contains_key("x-openai-internal-codex-responses-lite"));
        assert!(headers.contains_key("content-type"));
    }

    #[test]
    fn resolve_codex_coexist_custom_model_respects_slug_map_without_hijacking_official() {
        let db = Database::new_in_memory().unwrap();
        let provider = db
            .provider_create(
                &serde_json::from_value::<CreateProviderInput>(serde_json::json!({
                    "name": "AgentRouter",
                    "baseUrl": "https://router.example.com/v1"
                }))
                .unwrap(),
            )
            .unwrap();
        let key = db
            .api_key_create(
                &serde_json::from_value::<CreateApiKeyInput>(serde_json::json!({
                    "providerId": provider.id,
                    "value": "sk-test-coexist",
                    "alias": "Coexist",
                    "types": ["codex"],
                    "isActive": true
                }))
                .unwrap(),
            )
            .unwrap();
        let token = "session-coexist-test";
        db.proxy_session_create(&crate::models::ProxySession {
            session_token: token.into(),
            provider_id: provider.id,
            api_key_id: key.id.clone(),
            client_profile_id: None,
            project_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            session_kind: "desktop".into(),
            last_seen_at: "2026-01-01T00:00:00Z".into(),
            expires_at: None,
            revoked_at: None,
            revoked_reason: None,
            cli_type: Some("codex-app".into()),
            display_name: None,
            is_active: true,
            connection_config: None,
        })
        .unwrap();

        // Populate an alias entry for the official name to verify the coexist map blocks fallback.
        db.settings_set_value(
            &crate::shared_runtime::model_mapping::alias_table_key(&key.id, "codex"),
            r#"{"gpt-6.2-astra":"upstream-gpt"}"#,
        )
        .unwrap();

        let slug_map = serde_json::json!({
            "cc-use/gpt-6.2-astra": "gpt-6.2-astra",
            "deepseek-v4-flash": "deepseek-v4-flash"
        })
        .to_string();
        db.settings_set_value(
            crate::shared_runtime::CODEX_COEXIST_MODELS_SETTING_KEY,
            &slug_map,
        )
        .unwrap();

        assert_eq!(
            super::resolve_codex_coexist_custom_model(&db, token, "gpt-6.2-astra"),
            None
        );
        assert_eq!(
            super::resolve_codex_coexist_custom_model(&db, token, "cc-use/gpt-6.2-astra"),
            Some("gpt-6.2-astra".to_string())
        );
        assert_eq!(
            super::resolve_codex_coexist_custom_model(&db, token, "CC-USE/GPT-6.2-ASTRA"),
            Some("gpt-6.2-astra".to_string())
        );
        assert_eq!(
            super::resolve_codex_coexist_custom_model(&db, token, "deepseek-v4-flash"),
            Some("deepseek-v4-flash".to_string())
        );
    }

    #[test]
    fn resolve_codex_coexist_custom_model_supports_legacy_list_format() {
        let db = Database::new_in_memory().unwrap();
        db.settings_set_value(
            crate::shared_runtime::CODEX_COEXIST_MODELS_SETTING_KEY,
            r#"["deepseek-v4-flash","custom-x"]"#,
        )
        .unwrap();

        assert_eq!(
            super::resolve_codex_coexist_custom_model(&db, "session-missing", "deepseek-v4-flash"),
            Some("deepseek-v4-flash".to_string())
        );
        assert_eq!(
            super::resolve_codex_coexist_custom_model(&db, "session-missing", "gpt-6.2-astra"),
            None
        );
    }
}
