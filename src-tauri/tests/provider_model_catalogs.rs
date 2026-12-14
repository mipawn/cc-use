mod support;
use cc_use_lib::commands::providers::{
    models_dev_enrich_inner, models_dev_provider_preference_save_inner, models_dev_query_inner,
    provider_model_catalog_query_config_save_inner, provider_model_catalog_query_inner,
    ModelsDevEnrichInput, ModelsDevQueryInput, ProviderModelCatalogQueryInput,
};
use cc_use_lib::db::Database;
use cc_use_lib::models::{GatewayConnectionConfig, ProviderModelQueryConfig};
use cc_use_lib::shared_runtime::model_mapping::ClientModel;
use std::sync::{Arc, Mutex};
use support::TempDb;

fn model(id: &str) -> ClientModel {
    ClientModel {
        id: id.into(),
        display_name: format!("Name {id}"),
        context_window: Some(1_000_000),
        ..Default::default()
    }
}

#[test]
fn provider_catalog_round_trip_revision_conflict_and_independent_key_configuration() {
    let fixture = TempDb::new();
    let provider = support::create_provider(&fixture.db, "catalog-provider", "custom");
    let key = support::create_api_key(&fixture.db, &provider.id, "claude_code");
    let before = serde_json::to_value(fixture.db.api_key_get(&key.id).unwrap()).unwrap();
    assert_eq!(
        fixture
            .db
            .provider_model_catalog_get(&provider.id)
            .unwrap()
            .revision,
        0
    );
    let saved = fixture
        .db
        .provider_model_catalog_save(&provider.id, &[model("one"), model("one"), model("two")], 0)
        .unwrap();
    assert_eq!(saved.models.len(), 2);
    assert_eq!(saved.revision, 1);
    assert!(saved.models[0].is_1m_context());
    assert_eq!(saved.models[0].display_name, "Name one");
    assert!(fixture
        .db
        .provider_model_catalog_save(&provider.id, &[], 0)
        .unwrap_err()
        .contains("changed"));
    let reopened =
        Database::open_at(std::path::Path::new(fixture.db.conn.path().unwrap())).unwrap();
    let reloaded = reopened.provider_model_catalog_get(&provider.id).unwrap();
    assert_eq!(reloaded.models[0].id, "one");
    assert_eq!(reloaded.revision, 1);
    reopened
        .provider_model_catalog_save(&provider.id, &[], 1)
        .unwrap();
    assert_eq!(
        serde_json::to_value(fixture.db.api_key_get(&key.id).unwrap()).unwrap(),
        before
    );
    assert!(fixture
        .db
        .provider_model_catalog_get(&provider.id)
        .unwrap()
        .models
        .is_empty());
    fixture.db.provider_delete(&provider.id).unwrap();
    assert_eq!(
        fixture
            .db
            .conn
            .query_row("SELECT COUNT(*) FROM provider_model_catalogs", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap(),
        0
    );
}

#[test]
fn provider_catalog_validation_does_not_overwrite_saved_models() {
    let fixture = TempDb::new();
    let provider = support::create_provider(&fixture.db, "p", "custom");
    fixture
        .db
        .provider_model_catalog_save(&provider.id, &[model("good")], 0)
        .unwrap();
    for id in ["", "https://example.test/model", "bad id", "x\ny"] {
        assert!(fixture
            .db
            .provider_model_catalog_save(&provider.id, &[model(id)], 1)
            .is_err());
    }
    assert_eq!(
        fixture
            .db
            .provider_model_catalog_get(&provider.id)
            .unwrap()
            .models[0]
            .id,
        "good"
    );
}

#[tokio::test]
async fn independent_query_uses_saved_credentials_and_explicit_connection_without_writes() {
    use axum::{http::HeaderMap, routing::get, Router};
    let captured = Arc::new(Mutex::new(None));
    let capture = captured.clone();
    let app = Router::new().route(
        "/relay/v1/models",
        get(move |headers: HeaderMap| {
            let capture = capture.clone();
            async move {
                *capture.lock().unwrap() = Some(headers);
                axum::Json(
                    serde_json::json!({"data":[{"id":"actual","display_name":"Actual model"}]}),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let fixture = TempDb::new();
    let provider = support::create_provider(&fixture.db, "p", "custom");
    let key = support::create_api_key(&fixture.db, &provider.id, "claude_code");
    fixture.db.conn.execute("UPDATE api_keys SET client_configs=?1 WHERE id=?2",rusqlite::params![r#"{"claude_code":{"baseUrl":"https://must-not-use.invalid","proxyUserAgent":"wrong"}}"#,key.id]).unwrap();
    let db = Arc::new(Mutex::new(
        Database::open_at(std::path::Path::new(fixture.db.conn.path().unwrap())).unwrap(),
    ));
    let before = serde_json::to_value(db.lock().unwrap().api_key_get(&key.id).unwrap()).unwrap();
    let result = provider_model_catalog_query_inner(
        &db,
        ProviderModelCatalogQueryInput {
            provider_id: provider.id.clone(),
            api_key_id: key.id.clone(),
            connection_config: GatewayConnectionConfig {
                base_url: Some(format!("http://127.0.0.1:{port}/relay")),
                auth_scheme: "x-api-key".into(),
                user_agent: Some("independent/1".into()),
                strict_model_catalog: false,
            },
            models_dev_provider_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(result.models[0].id, "actual");
    let headers = captured.lock().unwrap().clone().unwrap();
    assert_eq!(headers["x-api-key"], key.value);
    assert!(!headers.contains_key("authorization"));
    assert_eq!(headers["user-agent"], "independent/1");
    let db = db.lock().unwrap();
    assert_eq!(
        serde_json::to_value(db.api_key_get(&key.id).unwrap()).unwrap(),
        before
    );
    assert_eq!(
        db.provider_model_catalog_get(&provider.id)
            .unwrap()
            .revision,
        0
    );
    let saved_cfg = db
        .provider_model_catalog_get(&provider.id)
        .unwrap()
        .query_config
        .expect("successful query persists queryConfig without advancing revision");
    assert_eq!(saved_cfg.api_key_id.as_deref(), Some(key.id.as_str()));
    assert_eq!(saved_cfg.auth_scheme, "x-api-key");
    assert_eq!(saved_cfg.user_agent.as_deref(), Some("independent/1"));
    task.abort();
}

#[tokio::test]
async fn models_dev_preference_enrich_and_query_round_trip() {
    let fixture = TempDb::new();
    let provider = support::create_provider(&fixture.db, "Custom Relay", "custom");
    let db = Arc::new(Mutex::new(
        Database::open_at(std::path::Path::new(fixture.db.conn.path().unwrap())).unwrap(),
    ));

    {
        let guard = db.lock().unwrap();
        assert_eq!(
            models_dev_provider_preference_save_inner(&guard, &provider.id, Some("anthropic"))
                .unwrap()
                .as_deref(),
            Some("anthropic")
        );
    }

    let query_res = models_dev_query_inner(
        &db,
        ModelsDevQueryInput {
            provider_id: Some(provider.id.clone()),
            models_dev_provider_id: None,
            search: None,
            supports_image: None,
            supports_reasoning: None,
            min_context_window: None,
            limit: Some(10),
        },
    )
    .await
    .unwrap();
    assert_eq!(query_res.saved_provider_id.as_deref(), Some("anthropic"));

    let enrich_res = models_dev_enrich_inner(
        &db,
        ModelsDevEnrichInput {
            provider_id: provider.id.clone(),
            models: vec![ClientModel {
                id: "my-custom-unknown-model".into(),
                display_name: "Custom Unknown".into(),
                ..Default::default()
            }],
            models_dev_provider_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(enrich_res.models.len(), 1);
    assert_eq!(enrich_res.models[0].id, "my-custom-unknown-model");

    {
        let guard = db.lock().unwrap();
        assert_eq!(
            models_dev_provider_preference_save_inner(&guard, &provider.id, None).unwrap(),
            None
        );
    }
}

#[test]
fn query_config_and_model_api_protocol_persist_across_catalog_saves() {
    let fixture = TempDb::new();
    let provider = support::create_provider(&fixture.db, "Catalog Meta", "custom");
    let key = support::create_api_key(&fixture.db, &provider.id, "claude_code");

    let saved_cfg = provider_model_catalog_query_config_save_inner(
        &fixture.db,
        &provider.id,
        Some(&ProviderModelQueryConfig {
            api_key_id: Some(format!("  {}  ", key.id)),
            base_url: Some("  https://relay.example.com/v1/  ".to_string()),
            auth_scheme: "x-goog-api-key".to_string(),
            user_agent: Some("  gemini-cli/1.0  ".to_string()),
        }),
    )
    .unwrap()
    .unwrap();
    assert_eq!(saved_cfg.api_key_id.as_deref(), Some(key.id.as_str()));
    assert_eq!(
        saved_cfg.base_url.as_deref(),
        Some("https://relay.example.com/v1")
    );
    assert_eq!(saved_cfg.auth_scheme, "x-goog-api-key");
    assert_eq!(saved_cfg.user_agent.as_deref(), Some("gemini-cli/1.0"));

    // Query config save alone keeps revision == 0
    assert_eq!(
        fixture
            .db
            .provider_model_catalog_get(&provider.id)
            .unwrap()
            .revision,
        0
    );

    // Saving catalog models normalizes `api` and preserves `query_config`
    let saved = fixture
        .db
        .provider_model_catalog_save(
            &provider.id,
            &[
                ClientModel {
                    id: "gemini-2.5-pro".to_string(),
                    display_name: "Gemini 2.5 Pro".to_string(),
                    api: Some("  GOOGLE-GENERATIVE-AI ".to_string()),
                    ..Default::default()
                },
                ClientModel {
                    id: "unknown-proto-model".to_string(),
                    display_name: "Unknown Proto".to_string(),
                    api: Some("invalid-protocol".to_string()),
                    ..Default::default()
                },
            ],
            0,
        )
        .unwrap();
    assert_eq!(saved.models[0].api.as_deref(), Some("google-generative-ai"));
    assert_eq!(saved.models[1].api, None);
    assert_eq!(saved.query_config, Some(saved_cfg.clone()));

    let reloaded = fixture.db.provider_model_catalog_get(&provider.id).unwrap();
    assert_eq!(reloaded.query_config, Some(saved_cfg));
}
