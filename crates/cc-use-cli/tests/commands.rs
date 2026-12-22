//! Launch-entry behavior tests: route selection must be explicit, and a
//! prepared launch must create the same instance state a GUI launch would.

use cc_use_cli::cmds::{self, Ctx, LaunchOptions};
use cc_use_lib::db::Database;
use cc_use_lib::models::{
    CreateApiKeyInput, CreateClientProfileInput, CreateProjectInput, CreateProviderInput,
    UpdateApiKeyInput, UpsertProjectBindingInput,
};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[test]
fn statusline_refreshes_cache_rate_from_each_payload() {
    // Child processes use a temporary home, never the user's application DB.
    let task_home = tempfile::tempdir().unwrap();
    for (usage, expected) in [
        (
            serde_json::json!({"input_tokens": 100, "cache_read_input_tokens": 850, "cache_creation_input_tokens": 50, "output_tokens": 5000}),
            "Cache 85.0%",
        ),
        (
            serde_json::json!({"input_tokens": 100, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 900}),
            "Cache 0.0%",
        ),
        (
            serde_json::json!({"input_tokens": 0, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 0}),
            "Cache 100.0%",
        ),
        (serde_json::Value::Null, "Cache —"),
        (serde_json::json!({"input_tokens": 1000}), "Cache —"),
        (
            serde_json::json!({"input_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}),
            "Cache —",
        ),
    ] {
        let payload = serde_json::json!({
            "model": {"display_name": "Sonnet"},
            "context_window": {"used_percentage": 42, "current_usage": usage}
        });
        let mut child = Command::new(env!("CARGO_BIN_EXE_cc-use-cli"))
            .arg("statusline")
            .env("HOME", task_home.path())
            .env("NO_COLOR", "1")
            .env_remove("CC_USE_INSTANCE_ID")
            .current_dir(task_home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run statusline");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.lines().next().unwrap().ends_with("│ unmanaged"));
        let details = text.lines().nth(1).unwrap();
        assert!(details.starts_with("[Sonnet] │ Context "), "{text}");
        assert!(details.contains("42%"), "{text}");
        assert!(details.ends_with(expected), "{text}");
        assert!(!text.contains('\x1b'), "NO_COLOR must be respected");
    }
}

#[test]
fn statusline_shows_only_the_current_instances_last_request() {
    let task_home = tempfile::tempdir().unwrap();
    let app_dir = if cfg!(debug_assertions) {
        "com.mipawn.cc-use.dev"
    } else {
        "com.mipawn.cc-use"
    };
    let db = Database::open_at(
        &task_home
            .path()
            .join("Library/Application Support")
            .join(app_dir)
            .join("data/cc-use.db"),
    )
    .unwrap();
    let fixture = seed(&db, "claude_code");
    let now = chrono::Utc::now().to_rfc3339();
    for (instance, session) in [("i-current", "s-current"), ("i-other", "s-other")] {
        db.conn
            .execute(
            "INSERT INTO proxy_sessions (session_token, provider_id, api_key_id, created_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
                [session, &fixture.provider_id, &fixture.key_a, &now],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO managed_instances (id, session_token, provider_id, api_key_id,
                cli_type, terminal_type, project_path, last_seen_at, launched_at, status)
             VALUES (?1, ?2, ?3, ?4, 'claude_code', 'terminal', ?5, ?6, ?6, 'running')",
                [
                    instance,
                    session,
                    &fixture.provider_id,
                    &fixture.key_a,
                    &fixture.project_path,
                    &now,
                ],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO request_logs (id, session_id, provider_id, api_key_id, created_at,
                output_tokens, first_token_ms, last_token_ms, latency_ms, outcome, is_streaming)
             VALUES (?1, ?2, ?3, ?4, ?5, CASE WHEN ?2 = 's-current' THEN 1000 ELSE 9000 END,
                2000, 12000, 50000, 'success', 1)",
                [
                    instance,
                    session,
                    &fixture.provider_id,
                    &fixture.key_a,
                    &now,
                ],
            )
            .unwrap();
    }
    let render = |instance: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cc-use-cli"))
            .arg("statusline")
            .env("HOME", task_home.path())
            .env("NO_COLOR", "1")
            .env("CC_USE_INSTANCE_ID", instance)
            .current_dir(task_home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"{}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.contains('\x1b'));
        text
    };
    let current = render("i-current");
    let lines = current.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);
    assert!(lines[1].starts_with("[Claude] │ Context "));
    assert!(lines[1].ends_with("Cache —"));
    assert!(!lines[1].contains("tok/s"));
    assert!(!lines[1].contains("TTFT"));
    assert_eq!(lines[2], "Last 100.0 tok/s │ TTFT 2.00s");
    let other = render("i-other");
    assert_eq!(other.lines().count(), 3);
    assert_eq!(other.lines().nth(2), Some("Last 900.0 tok/s │ TTFT 2.00s"));
    let unmanaged = render("unknown");
    assert_eq!(unmanaged.lines().count(), 2);
    assert!(unmanaged.contains("unmanaged"));
    assert!(!unmanaged.contains("tok/s"));
    db.conn
        .execute(
            "UPDATE request_logs SET last_token_ms = first_token_ms WHERE id = 'i-current'",
            [],
        )
        .unwrap();
    let unavailable = render("i-current");
    assert_eq!(unavailable.lines().count(), 3);
    assert_eq!(
        unavailable.lines().nth(2),
        Some("Last — tok/s │ TTFT 2.00s")
    );
    db.conn
        .execute("DELETE FROM request_logs WHERE id = 'i-current'", [])
        .unwrap();
    let no_requests = render("i-current");
    assert_eq!(no_requests.lines().count(), 3);
    assert_eq!(no_requests.lines().nth(2), Some("Last — tok/s │ TTFT —"));
}

#[test]
fn public_help_only_exposes_launch_commands() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cc-use-cli"))
        .arg("--help")
        .output()
        .expect("run CLI help");
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).expect("utf-8 help");
    assert!(help.contains("claude"));
    assert!(help.contains("grok"));
    for hidden in [
        "statusline",
        "setup-statusline",
        "install",
        "switch",
        "usage",
        "ls",
    ] {
        assert!(
            !help.contains(hidden),
            "unexpected public command: {hidden}\n{help}"
        );
    }

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cc-use-cli"))
        .args(["claude", "--help"])
        .output()
        .expect("run claude help");
    assert!(output.status.success());
    let claude_help = String::from_utf8(output.stdout).expect("utf-8 claude help");
    assert!(claude_help.contains("--profile"), "{claude_help}");
    assert!(claude_help.contains("--default"), "{claude_help}");

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cc-use-cli"))
        .args(["grok", "--help"])
        .output()
        .expect("run grok help");
    assert!(output.status.success());
    let grok_help = String::from_utf8(output.stdout).expect("utf-8 grok help");
    assert!(grok_help.contains("--profile"), "{grok_help}");
    assert!(grok_help.contains("--default"), "{grok_help}");
}

struct TempDb {
    db: Option<Database>,
    path: PathBuf,
}

impl TempDb {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cc-use-cli-test-{}.db", nanoid::nanoid!(8)));
        let db = Database::open_at(&path).expect("create temp database");
        Self { db: Some(db), path }
    }

    fn take(&mut self) -> Database {
        self.db.take().expect("database already taken")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("db-wal"));
        let _ = std::fs::remove_file(self.path.with_extension("db-shm"));
    }
}

struct Fixture {
    provider_id: String,
    key_a: String,
    key_b: String,
    project_path: String,
}

fn seed(db: &Database, cli_type: &str) -> Fixture {
    let provider = db
        .provider_create(&CreateProviderInput {
            query_config: None,
            request_headers: None,
            wallet_balance_script: None,
            name: "Example".to_string(),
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
        .expect("create provider");

    let make_key = |alias: &str| {
        db.api_key_create(&CreateApiKeyInput {
            query_config: None,
            usage_script: None,
            provider_id: provider.id.clone(),
            alias: Some(alias.to_string()),
            value: format!("sk-{}", alias),
            types: Some(vec![cli_type.to_string()]),
            priority: Some(0),
            is_active: Some(true),
            config: None,
            usage_type: None,
            usage_url: None,
            usage_path: None,
            usage_headers: None,
            model_mapping: None,
            client_configs: None,
            ..Default::default()
        })
        .expect("create api key")
    };
    let key_a = make_key("alpha");
    let key_b = make_key("bravo");

    let project_path = std::env::temp_dir()
        .join(format!("cc-use-cli-project-{}", nanoid::nanoid!(6)))
        .to_string_lossy()
        .to_string();
    db.project_create(&CreateProjectInput {
        name: "Demo".to_string(),
        path: project_path.clone(),
        group_name: None,
        remark: None,
        provider_id: Some(provider.id.clone()),
        api_key_id: Some(key_a.id.clone()),
        cli_type: Some(cli_type.to_string()),
        terminal_type: Some("terminal".to_string()),
        prelaunch_command: None,
    })
    .expect("create project");

    Fixture {
        provider_id: provider.id,
        key_a: key_a.id,
        key_b: key_b.id,
        project_path,
    }
}

#[test]
fn launch_without_tty_lists_routes_and_exits_two() {
    // Every launch is an explicit choice. Tests have no TTY, so the command
    // must list the routes and stop before creating instance state.
    let mut temp = TempDb::new();
    let _fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let ctx = Ctx::with_db(
        temp.take(),
        Some(std::env::temp_dir().join("cc-use-cli-no-project")),
    );

    let error = cmds::launch(&ctx, "claude_code").expect_err("must require an interactive choice");
    assert_eq!(error.code(), 2);
    assert!(error.message().contains("Example · alpha"));

    let instances = ctx.db.managed_instance_list_active().unwrap();
    assert!(instances.is_empty());
}

#[test]
fn launch_with_no_compatible_keys_fails_with_guidance() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let ctx = Ctx::with_db(temp.take(), Some(PathBuf::from(&fixture.project_path)));

    // No key enables grok in this fixture.
    let error = cmds::launch(&ctx, "grok").expect_err("nothing to launch with");
    assert_eq!(error.code(), 1);
    assert!(error.message().contains("grok"), "got: {}", error.message());
    let _ = fixture.provider_id;
    let _ = fixture.key_a;
    let _ = fixture.key_b;
}

fn create_profile(
    db: &Database,
    name: &str,
    client_kind: &str,
    provider_id: &str,
    api_key_id: &str,
    is_default: bool,
) -> cc_use_lib::models::ClientProfile {
    db.client_profile_create(&CreateClientProfileInput {
        name: name.to_string(),
        client_kind: client_kind.to_string(),
        provider_id: provider_id.to_string(),
        api_key_id: api_key_id.to_string(),
        model_config: None,
        connection_config: None,
        launch_env: None,
        is_default: Some(is_default),
    })
    .expect("create client profile")
}

struct ScriptGuard(PathBuf);

impl Drop for ScriptGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn assert_prepared_instance(
    ctx: &Ctx,
    launch: cmds::PreparedCliLaunch,
    expected_provider_id: &str,
    expected_key_id: &str,
    expected_profile_id: Option<&str>,
) {
    let script_guard = ScriptGuard(launch.prepared.script_path.clone());
    assert!(
        script_guard.0.exists(),
        "wrapper script should be generated"
    );
    assert_eq!(launch.provider_id, expected_provider_id);
    assert_eq!(launch.api_key_id, expected_key_id);
    assert_eq!(launch.profile_id.as_deref(), expected_profile_id);

    let instance = ctx
        .db
        .managed_instance_get(&launch.prepared.instance_id)
        .unwrap()
        .expect("managed instance created");
    assert_eq!(instance.provider_id.as_deref(), Some(expected_provider_id));
    assert_eq!(instance.api_key_id.as_deref(), Some(expected_key_id));
    assert_eq!(instance.client_profile_id.as_deref(), expected_profile_id);

    let session = ctx
        .db
        .proxy_session_get(&instance.session_token)
        .unwrap()
        .expect("proxy session created");
    assert_eq!(session.provider_id, expected_provider_id);
    assert_eq!(session.api_key_id, expected_key_id);
    assert_eq!(session.client_profile_id.as_deref(), expected_profile_id);
}

#[test]
fn prepare_launch_supports_non_interactive_profile_by_name_id_and_case() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let profile_a = create_profile(
        temp.db.as_ref().unwrap(),
        "Main Work",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_a,
        false,
    );
    let profile_b = create_profile(
        temp.db.as_ref().unwrap(),
        "Backup Line",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_b,
        false,
    );
    let ctx = Ctx::with_db(
        temp.take(),
        Some(std::env::temp_dir().join("cc-use-cli-no-project")),
    );

    let by_name = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("Main Work".to_string()),
            ..Default::default()
        },
    )
    .expect("launch by exact name");
    assert_prepared_instance(
        &ctx,
        by_name,
        &fixture.provider_id,
        &fixture.key_a,
        Some(&profile_a.id),
    );

    let by_id = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some(profile_b.id.clone()),
            ..Default::default()
        },
    )
    .expect("launch by profile id");
    assert_prepared_instance(
        &ctx,
        by_id,
        &fixture.provider_id,
        &fixture.key_b,
        Some(&profile_b.id),
    );

    let by_case = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("main work".to_string()),
            ..Default::default()
        },
    )
    .expect("launch by case-insensitive name");
    assert_prepared_instance(
        &ctx,
        by_case,
        &fixture.provider_id,
        &fixture.key_a,
        Some(&profile_a.id),
    );
}

#[test]
fn prepare_launch_with_default_honors_client_and_project_defaults() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let _profile_a = create_profile(
        temp.db.as_ref().unwrap(),
        "Alpha",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_a,
        false,
    );
    let profile_b = create_profile(
        temp.db.as_ref().unwrap(),
        "Bravo",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_b,
        false,
    );
    let mut ctx = Ctx::with_db(
        temp.take(),
        Some(std::env::temp_dir().join("cc-use-cli-no-project")),
    );

    let error = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            use_default: true,
            ..Default::default()
        },
    )
    .expect_err("multiple profiles without default should require choice");
    assert_eq!(error.code(), 2);
    assert!(error.message().contains("Alpha"), "{}", error.message());
    assert!(error.message().contains("Bravo"), "{}", error.message());

    let project = ctx.db.project_list().unwrap().into_iter().next().unwrap();
    ctx.db
        .project_binding_upsert(
            &project.id,
            &UpsertProjectBindingInput {
                cli_type: "claude_code".to_string(),
                provider_id: Some(fixture.provider_id.clone()),
                api_key_id: Some(fixture.key_b.clone()),
                client_profile_id: Some(profile_b.id.clone()),
                terminal_type: None,
                prelaunch_command: None,
            },
        )
        .unwrap();

    ctx.cwd = Some(PathBuf::from(&fixture.project_path));
    let launched = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            use_default: true,
            ..Default::default()
        },
    )
    .expect("project default profile should launch");
    assert_prepared_instance(
        &ctx,
        launched,
        &fixture.provider_id,
        &fixture.key_b,
        Some(&profile_b.id),
    );
}

#[test]
fn prepare_launch_with_client_default_profile_outside_project() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let _profile_a = create_profile(
        temp.db.as_ref().unwrap(),
        "Alpha",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_a,
        false,
    );
    let profile_default = create_profile(
        temp.db.as_ref().unwrap(),
        "Default Line",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_b,
        true,
    );
    let ctx = Ctx::with_db(
        temp.take(),
        Some(std::env::temp_dir().join("cc-use-cli-no-project")),
    );

    let launched = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            use_default: true,
            ..Default::default()
        },
    )
    .expect("client default profile should launch");
    assert_prepared_instance(
        &ctx,
        launched,
        &fixture.provider_id,
        &fixture.key_b,
        Some(&profile_default.id),
    );
}

#[test]
fn prepare_launch_reports_ambiguous_missing_unavailable_and_cross_client_profiles() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let dup_1 = create_profile(
        temp.db.as_ref().unwrap(),
        "Shared Name",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_a,
        false,
    );
    let dup_2 = create_profile(
        temp.db.as_ref().unwrap(),
        "Shared Name",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_b,
        false,
    );
    let _grok_profile = create_profile(
        temp.db.as_ref().unwrap(),
        "Grok Only",
        "grok",
        &fixture.provider_id,
        &fixture.key_a,
        false,
    );
    let ctx = Ctx::with_db(
        temp.take(),
        Some(std::env::temp_dir().join("cc-use-cli-no-project")),
    );

    let ambiguous = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("Shared Name".to_string()),
            ..Default::default()
        },
    )
    .expect_err("duplicate profile names must fail with NeedsChoice");
    assert_eq!(ambiguous.code(), 2);
    assert!(ambiguous.message().contains(&dup_1.id));
    assert!(ambiguous.message().contains(&dup_2.id));

    let missing = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("Does Not Exist".to_string()),
            ..Default::default()
        },
    )
    .expect_err("missing profile must fail with NeedsChoice");
    assert_eq!(missing.code(), 2);
    assert!(missing.message().contains("Shared Name"));

    let cross_client = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("Grok Only".to_string()),
            ..Default::default()
        },
    )
    .expect_err("cross-client profile must fail with Failed");
    assert_eq!(cross_client.code(), 1);
    assert!(cross_client.message().contains("grok"));

    ctx.db
        .api_key_update(&UpdateApiKeyInput {
            id: fixture.key_a.clone(),
            is_active: Some(false),
            ..Default::default()
        })
        .unwrap();
    let inactive = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some(dup_1.id.clone()),
            ..Default::default()
        },
    )
    .expect_err("inactive key profile must fail with Failed");
    assert_eq!(inactive.code(), 1);
    assert!(inactive.message().contains("已停用"));

    ctx.db
        .api_key_update(&UpdateApiKeyInput {
            id: fixture.key_b.clone(),
            is_exhausted: Some(true),
            ..Default::default()
        })
        .unwrap();
    let exhausted = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some(dup_2.id.clone()),
            ..Default::default()
        },
    )
    .expect_err("exhausted key profile must fail with Failed");
    assert_eq!(exhausted.code(), 1);
    assert!(exhausted.message().contains("已耗尽"));

    let both_unavailable = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("Shared Name".to_string()),
            ..Default::default()
        },
    )
    .expect_err("multiple unavailable profiles must report every match");
    assert_eq!(both_unavailable.code(), 1);
    assert!(both_unavailable.message().contains(&dup_1.id));
    assert!(both_unavailable.message().contains(&dup_2.id));
    assert!(both_unavailable.message().contains("已停用"));
    assert!(both_unavailable.message().contains("已耗尽"));
}

#[test]
fn prepare_launch_ignores_legacy_project_key_when_profiles_exist() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let _non_default = create_profile(
        temp.db.as_ref().unwrap(),
        "Legacy Key Profile",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_a,
        false,
    );
    let client_default = create_profile(
        temp.db.as_ref().unwrap(),
        "Client Default",
        "claude_code",
        &fixture.provider_id,
        &fixture.key_b,
        true,
    );
    let ctx = Ctx::with_db(temp.take(), Some(PathBuf::from(&fixture.project_path)));

    let launched = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            use_default: true,
            ..Default::default()
        },
    )
    .expect("client default profile should win over legacy project key");
    assert_prepared_instance(
        &ctx,
        launched,
        &fixture.provider_id,
        &fixture.key_b,
        Some(&client_default.id),
    );
}

#[test]
fn prepare_launch_falls_back_to_legacy_key_alias_when_no_profiles_exist() {
    let mut temp = TempDb::new();
    let fixture = seed(temp.db.as_ref().unwrap(), "claude_code");
    let ctx = Ctx::with_db(
        temp.take(),
        Some(std::env::temp_dir().join("cc-use-cli-no-project")),
    );

    let launched = cmds::prepare_launch(
        &ctx,
        "claude_code",
        &LaunchOptions {
            profile: Some("bravo".to_string()),
            ..Default::default()
        },
    )
    .expect("legacy key alias should launch non-interactively");
    assert_prepared_instance(&ctx, launched, &fixture.provider_id, &fixture.key_b, None);
}
