mod support;

use axum::extract::State as AxumState;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{any, post};
use axum::Router;
use cc_use_lib::models::{CreateApiKeyInput, CreateProviderInput, ProxySession};
use cc_use_lib::proxy::handler::proxy_handler;
use cc_use_lib::shared_runtime::model_mapping::alias_table_key;
use cc_use_lib::shared_runtime::{
    CODEX_COEXIST_MODELS_SETTING_KEY, CODEX_SESSION_TOKEN_SETTING_KEY,
};
use std::sync::{Arc, Mutex};
use support::build_proxy_state;
use tokio::net::TcpListener;

#[derive(Clone, Default)]
struct Captured {
    path: String,
    model: Option<String>,
    authorization: Option<String>,
    has_chatgpt_account_id: bool,
    has_cookie: bool,
    has_turn_state: bool,
}

async fn start_mock_upstream(captured: Arc<Mutex<Vec<Captured>>>) -> u16 {
    let app = Router::new()
        .route(
            "/v1/responses",
            post(
                |AxumState(log): AxumState<Arc<Mutex<Vec<Captured>>>>,
                 headers: HeaderMap,
                 body: axum::body::Bytes| async move {
                    let json: serde_json::Value =
                        serde_json::from_slice(&body).unwrap_or_default();
                    log.lock().unwrap().push(Captured {
                        path: "/v1/responses".to_string(),
                        model: json.get("model").and_then(|v| v.as_str()).map(String::from),
                        authorization: headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from),
                        has_chatgpt_account_id: headers.contains_key("chatgpt-account-id"),
                        has_cookie: headers.contains_key("cookie"),
                        has_turn_state: headers.contains_key("x-codex-turn-state"),
                    });
                    (
                        StatusCode::OK,
                        [("content-type", "application/json")],
                        r#"{"id":"resp_ok","object":"response","status":"completed","output":[]}"#,
                    )
                        .into_response()
                },
            ),
        )
        .with_state(captured);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    port
}

async fn start_proxy(state: Arc<cc_use_lib::proxy::ProxyState>) -> u16 {
    let app = Router::new()
        .fallback(any(proxy_handler))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    port
}

#[tokio::test]
async fn codex_coexist_rewrites_disambiguated_models_and_strips_chatgpt_headers() {
    let db_path = std::env::temp_dir().join(format!("cc-use-codex-coexist-{}.db", nanoid::nanoid!(8)));
    let db = cc_use_lib::db::Database::open_at(&db_path).unwrap();
    let captured = Arc::new(Mutex::new(Vec::<Captured>::new()));
    let upstream_port = start_mock_upstream(captured.clone()).await;
    let upstream_base = format!("http://127.0.0.1:{upstream_port}/v1");

    let provider = db
        .provider_create(
            &serde_json::from_value::<CreateProviderInput>(serde_json::json!({
                "name": "agentRouter",
                "baseUrl": upstream_base
            }))
            .unwrap(),
        )
        .unwrap();
    let key = db
        .api_key_create(
            &serde_json::from_value::<CreateApiKeyInput>(serde_json::json!({
                "providerId": provider.id,
                "value": "sk-third-party-test",
                "alias": "codex-key",
                "types": ["codex"],
                "isActive": true
            }))
            .unwrap(),
        )
        .unwrap();

    let session_token = "session-codex-coexist-e2e";
    db.proxy_session_create(&ProxySession {
            session_token: session_token.to_string(),
            provider_id: provider.id.clone(),
            api_key_id: key.id.clone(),
            client_profile_id: None,
            project_id: None,
            created_at: "2026-12-24T00:00:00Z".to_string(),
            session_kind: "desktop".to_string(),
            last_seen_at: "2026-12-24T00:00:00Z".to_string(),
            expires_at: None,
            revoked_at: None,
            revoked_reason: None,
            cli_type: Some("codex-app".to_string()),
            display_name: None,
            is_active: true,
            connection_config: None,
        })
        .unwrap();

    db.settings_set_value(CODEX_SESSION_TOKEN_SETTING_KEY, session_token)
        .unwrap();
    db.settings_set_value(
            CODEX_COEXIST_MODELS_SETTING_KEY,
            &serde_json::json!({
                "cc-use/gpt-6.2-astra": "gpt-6.2-astra",
                "cc-use/gpt-6.1-sol": "gpt-6.1-sol",
                "gpt-6-astra-cc-format": "gpt-6-astra-cc-format"
            })
            .to_string(),
        )
        .unwrap();
    // Verify that after disambiguation rewrite (`cc-use/gpt-6.1-sol` -> `gpt-6.1-sol`),
    // a user-configured upstream alias for `gpt-6.1-sol` still applies.
    db.settings_set_value(
            &alias_table_key(&key.id, "codex"),
            r#"{"gpt-6.1-sol":"upstream-sol-v2"}"#,
        )
        .unwrap();

    let state = build_proxy_state(db);
    let proxy_port = start_proxy(state).await;
    let client = reqwest::Client::new();

    // 1. Colliding model `cc-use/gpt-6.2-astra` -> rewritten to `gpt-6.2-astra`, ChatGPT headers stripped.
    let resp = client
        .post(format!(
            "http://127.0.0.1:{proxy_port}/backend-api/codex/responses"
        ))
        .header("authorization", "Bearer eyJ-official-oauth")
        .header("chatgpt-account-id", "acct-secret")
        .header("cookie", "session=secret")
        .header("x-codex-turn-state", "turn-secret")
        .json(&serde_json::json!({
            "model": "cc-use/gpt-6.2-astra",
            "input": "hello"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 2. Colliding model with alias `cc-use/gpt-6.1-sol` -> `gpt-6.1-sol` -> `upstream-sol-v2`.
    let resp2 = client
        .post(format!(
            "http://127.0.0.1:{proxy_port}/backend-api/codex/responses"
        ))
        .header("authorization", "Bearer eyJ-official-oauth")
        .header("chatgpt-account-id", "acct-secret")
        .json(&serde_json::json!({
            "model": "cc-use/gpt-6.1-sol",
            "input": "hello"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);

    // 3. Non-colliding model `gpt-6-astra-cc-format` -> sent as-is.
    let resp3 = client
        .post(format!(
            "http://127.0.0.1:{proxy_port}/backend-api/codex/responses"
        ))
        .header("authorization", "Bearer eyJ-official-oauth")
        .json(&serde_json::json!({
            "model": "gpt-6-astra-cc-format",
            "input": "hello"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp3.status(), StatusCode::OK);

    let log = captured.lock().unwrap().clone();
    assert_eq!(log.len(), 3);

    assert_eq!(log[0].path, "/v1/responses");
    assert_eq!(log[0].model.as_deref(), Some("gpt-6.2-astra"));
    assert_eq!(
        log[0].authorization.as_deref(),
        Some("Bearer sk-third-party-test")
    );
    assert!(!log[0].has_chatgpt_account_id);
    assert!(!log[0].has_cookie);
    assert!(!log[0].has_turn_state);

    assert_eq!(log[1].path, "/v1/responses");
    assert_eq!(log[1].model.as_deref(), Some("upstream-sol-v2"));
    assert_eq!(
        log[1].authorization.as_deref(),
        Some("Bearer sk-third-party-test")
    );
    assert!(!log[1].has_chatgpt_account_id);

    assert_eq!(log[2].path, "/v1/responses");
    assert_eq!(log[2].model.as_deref(), Some("gpt-6-astra-cc-format"));
    assert_eq!(
        log[2].authorization.as_deref(),
        Some("Bearer sk-third-party-test")
    );

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
    let _ = std::fs::remove_file(db_path.with_extension("db-shm"));
}
