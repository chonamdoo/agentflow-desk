//! A provider that exists only in the registry and in one adapter reaches its first answer.
#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use af_desk_server::features::af_cli::attach_plan::exec_args_has_non_interactive_permission;
use af_desk_server::features::af_cli::cli::WorkerAutonomyPreset;
use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

#[path = "common/codemode.rs"]
pub mod codemode;
mod fourth_provider;

use fourth_provider::{Install, by, call, item};

const NEW: SupportedProvider = SupportedProvider::Synthetic;
const RESTART_NOTICE: &str = "The server stopped before the previous turn finished.";

#[tokio::test]
async fn a_fourth_provider_goes_from_registration_to_its_first_answer() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "answer");
    let srv = install.boot().await;

    let (_, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    let sent = snapshot["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .find(|provider| provider["id"] == NEW.id())
        .expect("new provider in snapshot");
    assert_eq!(sent["displayName"], NEW.descriptor().display_name);
    assert_eq!(sent["enabled"], true);
    assert_eq!(
        install.allowlist_ids(),
        [
            "claude",
            "grok",
            NEW.id(),
            SupportedProvider::SyntheticLocal.id()
        ]
    );

    let answer = install
        .first_answer(srv.port(), NEW.id())
        .await
        .expect("answer");
    assert!(answer.contains("first answer"), "{answer}");

    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_removed_fourth_provider_stays_refused_after_a_restart() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "removed");
    let srv = install.boot().await;
    let (status, body) = call(
        srv.port(),
        Method::PATCH,
        "/api/settings",
        json!({"providers": {"allowlist": [
            {"provider": "claude", "model": "default", "account": "default"}
        ]}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    srv.shutdown().await;

    let srv = install.boot().await;
    assert_eq!(install.allowlist_ids(), ["claude"]);
    assert_eq!(
        install.first_answer(srv.port(), NEW.id()).await,
        Err((StatusCode::CONFLICT, json!("model_not_allowed")))
    );

    let _ = fs::remove_dir_all(&install.root);
}

fn collect_text(value: &Value, found: &mut String) {
    match value {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(inner @ (Value::Object(_) | Value::Array(_))) => collect_text(&inner, found),
            _ => {
                found.push_str(text);
                found.push('\n');
            }
        },
        Value::Array(items) => items.iter().for_each(|item| collect_text(item, found)),
        Value::Object(map) => map.values().for_each(|item| collect_text(item, found)),
        _ => {}
    }
}

fn install_recording_cli_that_can_hang(root: &Path) -> PathBuf {
    let recorder = root.join("recorder");
    fs::copy(env!("CARGO_BIN_EXE_fake_provider"), &recorder).expect("copy fake provider");
    fs::write(
        recorder.with_extension("json"),
        json!({
            "provider": "probe",
            "record": root.join("record.json"),
            "responses": codemode::agy_measured_acp_responses()
        })
        .to_string(),
    )
    .expect("configure fake provider");
    let cli = root.join("cli");
    fs::write(
        &cli,
        format!(
            r#"#!/bin/sh
if [ -e "{root}/hang" ]; then
  case " $* " in
    *" -p "*|*" exec "*|*" acp "*) printf '%s\n' "$$" >> "{root}/hung"; exec /bin/sleep 120 ;;
  esac
fi
exec "{root}/recorder" "$@"
"#,
            root = root.display()
        ),
    )
    .expect("write cli");
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
    cli
}

async fn boot_process(root: &Path, cli: &Path) -> codemode::ChildServer {
    let home = root.join("home");
    codemode::spawn_server_subprocess(
        root,
        Some(cli),
        &[("HOME", home.to_str()), ("PATH", Some("/usr/bin:/bin"))],
    )
    .await
}

async fn request(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    codemode::http_req_with_bearer(port, method, path, codemode::TEST_TOKEN, body)
        .await
        .expect("request")
}

async fn start_chat(port: u16, root: &Path, provider: &str, text: &str) -> String {
    let (status, created) = request(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": provider,
            "input": { "text": text },
            "cwd": root.join("repo").display().to_string()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{provider}: {created}");
    created["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

async fn snapshot(port: u16, sid: &str) -> Value {
    let path = format!("/api/sessions/{sid}/snapshot");
    request(port, Method::GET, &path, None).await.1
}

async fn times_listed(port: u16, sid: &str) -> usize {
    let (_, resumable) = request(port, Method::GET, "/api/sessions/resumable", None).await;
    resumable["sessions"]
        .as_array()
        .expect("resumable sessions")
        .iter()
        .filter(|row| row["id"] == sid)
        .count()
}

#[tokio::test]
async fn a_chat_cut_by_a_restart_is_listed_once_and_resumed_with_the_notice_on_every_provider() {
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let root = codemode::unique_temp_dir("restart-cut");
        for dir in ["repo", "home", "data"] {
            fs::create_dir_all(root.join(dir)).expect("case dir");
        }
        fs::write(
            root.join("data/settings.json"),
            json!({"providers": {"allowlist": [
                {"provider": id, "model": "default", "account": "default"}
            ]}})
            .to_string(),
        )
        .expect("write settings");
        let cli = install_recording_cli_that_can_hang(&root);
        fs::write(root.join("hang"), "").expect("hang marker");

        let server = boot_process(&root, &cli).await;
        let sid = start_chat(server.port, &root, id, "send the report").await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !root.join("hung").exists() {
            assert!(tokio::time::Instant::now() < deadline, "{id}: no turn");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        drop(server);
        for pid in fs::read_to_string(root.join("hung")).expect("pids").lines() {
            let _ = Command::new("kill")
                .args(["-9", pid])
                .stderr(Stdio::null())
                .status();
        }
        fs::remove_file(root.join("hang")).expect("stop hanging");

        let server = boot_process(&root, &cli).await;
        assert_eq!(times_listed(server.port, &sid).await, 1, "{id}");
        let other = start_chat(server.port, &root, id, "another chat").await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while snapshot(server.port, &other).await["session"]["status"] != "idle" {
            assert!(tokio::time::Instant::now() < deadline, "{id}: still busy");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let turns = snapshot(server.port, &sid).await["turns"].clone();
        assert_eq!(turns.as_array().map(Vec::len), Some(1), "{id}: {turns}");

        let path = format!("/api/sessions/{sid}/resume-recovery");
        let (status, body) = request(server.port, Method::POST, &path, Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let delivered = loop {
            let mut found = String::new();
            if let Ok(raw) = fs::read_to_string(root.join("record.json")) {
                collect_text(&serde_json::from_str(&raw).expect("record"), &mut found);
            }
            if found.contains(RESTART_NOTICE) {
                break found;
            }
            assert!(tokio::time::Instant::now() < deadline, "{id}: {found}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(
            delivered.matches(RESTART_NOTICE).count(),
            1,
            "{id}: {delivered}"
        );
        assert_eq!(
            delivered.matches("send the report").count(),
            1,
            "{id}: {delivered}"
        );
        assert!(
            delivered.contains("Last request:\nsend the report"),
            "{id}: {delivered}"
        );
        assert_eq!(times_listed(server.port, &sid).await, 0, "{id}");

        drop(server);
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn a_fourth_provider_never_receives_the_permission_flags_of_the_cli_whose_output_it_shares() {
    let same_output = SupportedProvider::ALL
        .into_iter()
        .find(|other| {
            *other != NEW && other.descriptor().turn.output == NEW.descriptor().turn.output
        })
        .expect("a provider with the same output format");
    let bypass: Vec<String> = WorkerAutonomyPreset::FullBypass
        .exec_args(same_output)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(exec_args_has_non_interactive_permission(
        same_output,
        &bypass
    ));
    assert!(!exec_args_has_non_interactive_permission(NEW, &bypass));
    for preset in [
        WorkerAutonomyPreset::Interactive,
        WorkerAutonomyPreset::WorkspaceAuto,
        WorkerAutonomyPreset::FullBypass,
    ] {
        assert!(preset.exec_args(NEW).is_empty(), "{preset:?}");
    }
}

#[tokio::test]
async fn owner_enable_without_allowlist_records_seed_so_removed_fourth_provider_stays_refused_after_restart()
 {
    let install = Install::existing_before_the_provider_was_registered(NEW, "owner-enable-seed");
    fs::write(
        install.root.join("data/settings.json"),
        json!({"providers": {"disabled": ["codex"]}}).to_string(),
    )
    .expect("write settings without allowlist");
    let db = install.open_db();
    db.patch_settings_json_for_actor(
        &install.root.join("data"),
        &json!({"providers": {"disabled": []}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner enables codex without allowlist");
    assert!(install.allowlist_ids().contains(&NEW.id().to_string()));
    let kept: Vec<Value> = af_desk_db::settings::read_provider_allowlist(
        &af_desk_db::read_settings_json(&install.root.join("data")),
    )
    .expect("allowlist")
    .into_iter()
    .filter(|entry| entry.provider != NEW.id())
    .map(|entry| {
        json!({
            "provider": entry.provider,
            "model": entry.model,
            "account": entry.account,
        })
    })
    .collect();
    db.patch_settings_json_for_actor(
        &install.root.join("data"),
        &json!({"providers": {"allowlist": kept}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner removes fourth provider");
    drop(db);

    let srv = install.boot().await;
    assert!(!install.allowlist_ids().contains(&NEW.id().to_string()));
    assert_eq!(
        install.first_answer(srv.port(), NEW.id()).await,
        Err((StatusCode::CONFLICT, json!("model_not_allowed")))
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn non_storable_binding_harnesses_return_400_and_fourth_provider_subscription_uses_registry()
{
    let install = Install::existing_before_the_provider_was_registered(NEW, "binding-and-sub");
    let srv = install.boot().await;

    let storable: Vec<&str> = SupportedProvider::ALL
        .into_iter()
        .map(|provider| provider.provider_id().registration().bot_binding_harness)
        .collect();
    assert_eq!(storable[..3], ["claude-code", "codex", "agy"]);
    assert!(storable.contains(&NEW.id()), "{storable:?}");
    for accepted in &storable {
        let (status, body) = call(
            srv.port(),
            Method::PUT,
            &format!("/api/bots/provider-bindings/bind-{accepted}"),
            json!({"harness": accepted, "model": "model-1", "authMode": "none"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{accepted}: {body}");
    }
    let (_, listed) = call(
        srv.port(),
        Method::GET,
        "/api/bots/provider-bindings",
        Value::Null,
    )
    .await;
    for accepted in &storable {
        assert!(
            listed["bindings"].as_array().is_some_and(|bindings| {
                bindings.iter().any(|b| {
                    b["bindingId"] == format!("bind-{accepted}") && b["harness"] == *accepted
                })
            }),
            "{accepted}: {listed}"
        );
    }

    for rejected in [
        "claude",
        "antigravity",
        "synthetic-cli",
        "never-registered",
        "opencode",
    ] {
        let (status, body) = call(
            srv.port(),
            Method::PUT,
            "/api/bots/provider-bindings/bind-fourth-bad",
            json!({
                "harness": rejected,
                "model": "synthetic-1",
                "authMode": "none"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}: {body}");
        assert_eq!(
            body["error"]["code"], "unsupported_harness",
            "{rejected}: {body}"
        );
    }
    srv.shutdown().await;

    let db = install.open_db();
    db.create_bot(&json!({
        "botId": "bot-fourth",
        "slug": "bot-fourth",
        "displayName": "Fourth Bot"
    }))
    .expect("create bot");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, vault_secret_ref, created_at, updated_at) \
             VALUES ('acc-fourth-api', ?1, 'Fourth API', 'api_key', 1, 'host_default', 'vault:fourth', 't', 't')",
            [NEW.id()],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
            af_desk_db::rusqlite::params![
                "bot_provider_pref:bot-fourth",
                json!({ "harness": NEW.id(), "accountId": "acc-fourth-api" }).to_string(),
            ],
        )?;
        Ok(())
    })
    .expect("seed fourth provider api_key preference");
    assert!(
        !db.bot_requires_owner_only_chat("bot-fourth")
            .expect("read_bots subscription check for registered fourth provider"),
        "registered fourth provider with verified api_key must not require subscription"
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, vault_secret_ref, created_at, updated_at) \
             VALUES ('acc-unknown-api', 'never-registered', 'Unknown API', 'api_key', 1, 'host_default', 'vault:u', 't', 't')",
            [],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
            af_desk_db::rusqlite::params![
                "bot_provider_pref:bot-fourth",
                json!({ "harness": "never-registered", "accountId": "acc-unknown-api" }).to_string(),
            ],
        )?;
        Ok(())
    })
    .expect("seed unregistered provider preference");
    assert!(
        db.bot_requires_owner_only_chat("bot-fourth")
            .expect("read_bots subscription check for unregistered provider")
    );
    let _ = fs::remove_dir_all(&install.root);
}

#[cfg(unix)]
#[tokio::test]
async fn fourth_provider_orphan_cli_is_reaped_on_restart() {
    use std::process::Stdio;
    use std::time::Duration;

    use af_desk_db::session_cli_processes::RecordSessionCliProcessInput;
    use af_qa_node::process_identity::{
        capture_verified_cli_process_identity, is_process_group_alive,
    };

    let install = Install::existing_before_the_provider_was_registered(NEW, "orphan-cli");
    let srv = install.boot().await;
    let snap = install
        .first_turn(srv.port(), NEW.id())
        .await
        .expect("first turn");
    let sid = snap["session"]["id"].as_str().expect("sid").to_string();
    srv.shutdown().await;

    let db = install.open_db();
    assert!(
        db.list_session_cli_processes(Some(&sid))
            .expect("list after clean turn")
            .is_empty()
    );
    let mut matching_child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "sleep 30"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn matching fourth cli");
    let matching_pid = matching_child.id().expect("matching pid");

    let cap_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let ident = loop {
        if let Some(ident) = capture_verified_cli_process_identity(matching_pid)
            && ident.start_time.is_some()
            && ident.boot_id.is_some()
        {
            break ident;
        }
        assert!(
            tokio::time::Instant::now() < cap_deadline,
            "timed out capturing matching identity"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    db.record_session_cli_process(&RecordSessionCliProcessInput {
        session_id: &sid,
        turn_id: "orphan-matching",
        cli_pid: ident.pid,
        cli_pgid: ident.pgid,
        cli_start_time: ident.start_time.as_deref(),
        cli_boot_id: ident.boot_id.as_deref(),
    })
    .expect("record matching");
    drop(db);

    let reap_waiter = tokio::spawn(async move {
        let _ = matching_child.wait().await;
    });
    let srv = install.boot().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), reap_waiter).await;

    assert!(
        !is_process_group_alive(matching_pid),
        "matching orphan CLI for fourth provider must be reaped on restart"
    );
    let (st, ok_msg) = call(
        srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        json!({ "text": "next fourth turn" }),
    )
    .await;
    assert!(st.is_success(), "{st} {ok_msg}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn fourth_provider_refuses_history_preview_and_uses_registry_label_in_usage_report() {
    assert!(!NEW.descriptor().capabilities.history_hide);
    let install = Install::whose_cli_prints(
        NEW,
        "history-and-usage-label",
        r#"{"type":"result","result":"first answer","session_id":"synthetic-s-1","usage":{"input_tokens":12,"output_tokens":3}}"#,
    );
    let srv = install.boot().await;

    let (status, history) = call(
        srv.port(),
        Method::GET,
        &format!("/api/providers/{}/history", NEW.id()),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{history}");
    assert_eq!(history["error"]["code"], "unsupported", "{history}");
    let message = history["error"]["message"]
        .as_str()
        .expect("history error message");
    assert!(message.contains(NEW.id()), "{message}");
    assert!(message.contains("no history"), "{message}");

    let snapshot = install
        .first_turn(srv.port(), NEW.id())
        .await
        .expect("turn");
    assert!(item(&snapshot, "assistant_message").is_some(), "{snapshot}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let report = loop {
        let (status, body) = call(srv.port(), Method::GET, "/api/usage/report", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if body["totals"]["turns"] == 1 {
            break body;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "usage report missing turn: {body}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    let bucket = by(&report["byProvider"], |row| row["key"] == NEW.id())
        .expect("provider bucket in usage report");
    assert_eq!(bucket["label"], NEW.descriptor().display_name, "{bucket}");

    let series = by(&report["series"]["provider"], |row| row["key"] == NEW.id())
        .expect("provider series in usage report");
    assert_eq!(series["label"], NEW.descriptor().display_name, "{series}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_fourth_provider_and_agy_save_as_workflow_defaults_and_steps() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "workflow-default");
    let srv = install.boot().await;

    for provider in SupportedProvider::ALL {
        let (status, body) = call(
            srv.port(),
            Method::PATCH,
            "/api/settings",
            json!({
                "af": {
                    "workflowDefaults": {
                        "custom-flow": {
                            "provider": provider.id(),
                            "model": "model-1",
                            "effort": "high",
                            "steps": {
                                "plan": { "provider": provider.id(), "model": "model-plan" }
                            }
                        }
                    }
                }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{}: {body}", provider.id());
        assert_eq!(
            body["af"]["workflowDefaults"]["custom-flow"]["provider"],
            json!(provider.id())
        );
        assert_eq!(
            body["af"]["workflowDefaults"]["custom-flow"]["steps"]["plan"]["provider"],
            json!(provider.id())
        );

        let (get_st, get_body) = call(srv.port(), Method::GET, "/api/settings", Value::Null).await;
        assert_eq!(get_st, StatusCode::OK, "{get_body}");
        assert_eq!(
            get_body["af"]["workflowDefaults"]["custom-flow"]["provider"],
            json!(provider.id())
        );
        assert_eq!(
            get_body["af"]["workflowDefaults"]["custom-flow"]["steps"]["plan"]["provider"],
            json!(provider.id())
        );

        for alias in provider.provider_id().registration().aliases {
            let (alias_st, alias_body) = call(
                srv.port(),
                Method::PATCH,
                "/api/settings",
                json!({
                    "af": {
                        "workflowDefaults": {
                            "custom-flow": {
                                "provider": alias,
                                "steps": { "plan": { "provider": alias } }
                            }
                        }
                    }
                }),
            )
            .await;
            assert_eq!(alias_st, StatusCode::OK, "{alias}: {alias_body}");
            assert_eq!(
                alias_body["af"]["workflowDefaults"]["custom-flow"]["provider"],
                json!(provider.id())
            );
            assert_eq!(
                alias_body["af"]["workflowDefaults"]["custom-flow"]["steps"]["plan"]["provider"],
                json!(provider.id())
            );
        }
    }

    for invalid in ["never-registered", "", " ", "../evil"] {
        let (bad_st, bad_body) = call(
            srv.port(),
            Method::PATCH,
            "/api/settings",
            json!({
                "af": {
                    "workflowDefaults": {
                        "custom-flow": { "provider": invalid }
                    }
                }
            }),
        )
        .await;
        assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{invalid}: {bad_body}");
        assert_eq!(bad_body["error"]["code"], "invalid_settings_patch");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[test]
fn fourth_provider_parity_across_pm_mcp_grade_d_and_pm_swarm_db() {
    use af_desk_db::{NewPmSwarmSlice, SliceMode, SliceProvenance};
    use af_desk_server::features::af_cli::grade_d_model_preset::{
        GradeDExecResolution, GradeDModelSpec, build_grade_d_exec_args_with_passthrough,
    };
    use af_desk_server::orchestration::pm_mcp::{PM_TOOL_START_SESSION, pm_tool_definitions};

    let start_tool = pm_tool_definitions()
        .into_iter()
        .find(|d| d["name"] == PM_TOOL_START_SESSION)
        .expect("start_session definition");
    let enum_values: Vec<&str> = start_tool["inputSchema"]["properties"]["provider"]["enum"]
        .as_array()
        .expect("provider enum")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(enum_values.contains(&NEW.id()), "{enum_values:?}");
    assert!(
        !enum_values.contains(&SupportedProvider::SyntheticLocal.id()),
        "{enum_values:?}"
    );
    assert!(
        !enum_values.contains(&SupportedProvider::Agy.id()),
        "{enum_values:?}"
    );

    let spec = GradeDModelSpec {
        provider: NEW.id().to_string(),
        model: "synthetic-1".to_string(),
        effort: None,
    };
    let GradeDExecResolution::Pinned(exec) =
        build_grade_d_exec_args_with_passthrough(&spec, false).expect("pin fourth provider")
    else {
        panic!("expected Pinned");
    };
    assert_eq!(exec.raw_args, vec!["--model", "synthetic-1"]);

    let db = af_desk_db::DeskDb::open_in_memory(None).expect("open db");
    for (idx, provider) in ["claude", "codex", "agy", NEW.id(), "acme-coder"]
        .into_iter()
        .enumerate()
    {
        let created = db
            .create_pm_swarm_slice(NewPmSwarmSlice {
                slice_id: format!("fourth-slice-{idx}"),
                project_id: "proj-fourth".to_string(),
                mode: SliceMode::Single,
                provenance: SliceProvenance::User,
                declared_owned_paths_json: "[\"src/\"]".to_string(),
                plan_id: None,
                plan_sha: None,
                authorized_estop_epoch: 0,
                request_id: format!("fourth-req-{idx}"),
                pinned_provider: provider.to_string(),
                pinned_model: "model-1".to_string(),
                pinned_effort: None,
            })
            .unwrap_or_else(|err| panic!("expected {provider} accepted: {err:?}"));
        assert_eq!(created.pinned_provider, provider);
    }
}

#[tokio::test]
async fn fourth_provider_emits_all_web_unblock_descriptor_fields_with_safe_defaults() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "descriptor-fields");
    let srv = install.boot().await;
    install.seed_host_account_models(&srv).await;

    let (snap_st, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    assert_eq!(snap_st, StatusCode::OK);
    let snap_providers = snapshot["providers"]
        .as_array()
        .expect("snapshot providers");

    let (prov_st, prov_body) = call(srv.port(), Method::GET, "/api/providers", Value::Null).await;
    assert_eq!(prov_st, StatusCode::OK);
    let api_providers = prov_body["providers"].as_array().expect("api providers");

    let (setup_st, setup_body) =
        call(srv.port(), Method::GET, "/api/setup/status", Value::Null).await;
    assert_eq!(setup_st, StatusCode::OK);
    let checks = setup_body["checks"].as_array().expect("setup checks");

    let (bot_st, bot_body) = call(
        srv.port(),
        Method::POST,
        "/api/bots",
        json!({ "displayName": "Descriptor Bot", "slug": "descriptor-bot" }),
    )
    .await;
    assert_eq!(bot_st, StatusCode::CREATED, "{bot_body}");
    let bot_id = bot_body["botId"]
        .as_str()
        .or_else(|| bot_body["bot"]["botId"].as_str())
        .expect("botId");
    let (models_st, models_body) = call(
        srv.port(),
        Method::GET,
        &format!("/api/bots/{bot_id}/chat-models"),
        Value::Null,
    )
    .await;
    assert_eq!(models_st, StatusCode::OK, "{models_body}");
    let models = models_body["models"].as_array().expect("chat models");
    let synthetic_model = models
        .iter()
        .find(|m| m["provider"] == NEW.id())
        .expect("synthetic chat model");
    assert_eq!(synthetic_model["supportsBoxing"], false);
    assert_eq!(synthetic_model["supportsHorizontal"], false);

    for provider in SupportedProvider::ALL {
        let desc = provider.descriptor();
        let reg = provider.provider_id().registration();
        let dto = snap_providers
            .iter()
            .find(|p| p["id"] == desc.id)
            .expect("snapshot provider dto");
        assert_eq!(dto["botBindingHarness"], reg.bot_binding_harness);
        assert_eq!(dto["skillsDir"], json!(desc.skills.user_dir));
        assert_eq!(dto["projectSkillsDir"], json!(desc.skills.project_dir));
        assert_eq!(dto["subagentDir"], json!(desc.skills.subagent_dir));
        assert_eq!(dto["subagentFormat"], json!(desc.skills.subagent_format));
        assert_eq!(
            dto["capabilities"]["mcpSse"],
            desc.capabilities.mcp_sse.is_native()
        );

        let listed = api_providers
            .iter()
            .find(|p| p["id"] == desc.id)
            .expect("api provider entry");
        assert_eq!(listed["botBindingHarness"], reg.bot_binding_harness);
        assert_eq!(listed["skillsDir"], json!(desc.skills.user_dir));
        assert_eq!(listed["projectSkillsDir"], json!(desc.skills.project_dir));
        assert_eq!(listed["subagentDir"], json!(desc.skills.subagent_dir));
        assert_eq!(listed["subagentFormat"], json!(desc.skills.subagent_format));
        assert_eq!(listed["mcpSse"], desc.capabilities.mcp_sse.is_native());

        let check = checks
            .iter()
            .find(|c| c["id"] == desc.id)
            .expect("setup check");
        assert_eq!(check["sdkRequired"], desc.setup.sdk_required);
    }

    for fourth in [NEW, SupportedProvider::SyntheticLocal] {
        let dto = snap_providers
            .iter()
            .find(|p| p["id"] == fourth.id())
            .expect("fourth snapshot provider");
        assert_eq!(dto["botBindingHarness"], fourth.id());
        assert_eq!(dto["skillsDir"], Value::Null);
        assert_eq!(dto["projectSkillsDir"], Value::Null);
        assert_eq!(dto["subagentDir"], Value::Null);
        assert_eq!(dto["subagentFormat"], "none");
        assert_eq!(dto["capabilities"]["mcpSse"], false);

        let check = checks
            .iter()
            .find(|c| c["id"] == fourth.id())
            .expect("fourth setup check");
        assert_eq!(check["sdkRequired"], false);
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn d20_s3_synthetic_n_accounts_and_fail_closed_login() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "d20-s3-syn");
    let srv = install.boot().await;
    let local = SupportedProvider::SyntheticLocal;

    for idx in 1..=3 {
        let id = format!("acc-syn-{idx}");
        let (st, created) = call(
            srv.port(),
            Method::POST,
            "/api/provider-accounts",
            json!({
                "id": id,
                "providerKind": NEW.id(),
                "label": format!("Synthetic #{idx}"),
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{id}"),
                "enabled": true
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st_list, list_body) = call(
        srv.port(),
        Method::GET,
        "/api/provider-accounts",
        Value::Null,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK, "{list_body}");
    let syn_count = list_body["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .filter(|row| row["account"]["providerKind"] == NEW.id())
        .count();
    assert!(
        syn_count >= 3,
        "expected >=3 synthetic accounts, got {syn_count}"
    );
    let caps_by_provider = list_body["accountCapabilitiesByProvider"]
        .as_object()
        .expect("accountCapabilitiesByProvider");
    for provider in [NEW, local] {
        let wire_caps: af_protocol::ProviderAccountCapabilities =
            serde_json::from_value(caps_by_provider[provider.id()].clone()).expect("caps");
        assert_eq!(wire_caps, provider.account_capabilities());
        assert!(!wire_caps.isolated_multi_profile);
    }

    let (st_syn_start, syn_start) = call(
        srv.port(),
        Method::POST,
        "/api/provider-accounts/acc-syn-1/login-command",
        json!({"action": "start", "requestId": "d20-s3-syn-start"}),
    )
    .await;
    assert_eq!(st_syn_start, StatusCode::CONFLICT, "{syn_start}");
    assert_eq!(
        syn_start["error"]["code"], "login_unsupported",
        "{syn_start}"
    );

    let (st_loc, loc_created) = call(
        srv.port(),
        Method::POST,
        "/api/provider-accounts",
        json!({
            "id": "acc-syn-local-1",
            "providerKind": local.id(),
            "label": "Synthetic Local #1",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-syn-local-1",
            "enabled": true
        }),
    )
    .await;
    assert_eq!(st_loc, StatusCode::CREATED, "{loc_created}");
    let (st_loc_start, loc_start) = call(
        srv.port(),
        Method::POST,
        "/api/provider-accounts/acc-syn-local-1/login-command",
        json!({"action": "start", "requestId": "d20-s3-syn-local-start"}),
    )
    .await;
    assert_eq!(st_loc_start, StatusCode::CONFLICT, "{loc_start}");
    assert_eq!(
        loc_start["error"]["code"], "login_unsupported",
        "{loc_start}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[test]
fn fourth_provider_resolves_per_model_orchestration_through_registry_and_discovery() {
    use af_desk_server::model_discovery::{
        resolve_model_orchestration_for_entry, with_model_traits,
    };
    use af_desk_server::providers::synthetic::{
        SYNTHETIC_LOCAL_MODEL_ID, SYNTHETIC_MODEL_ID, SYNTHETIC_SINGLE_MODEL_ID,
        SYNTHETIC_SUBAGENT_MODEL_ID, SYNTHETIC_SWARM_MODEL_ID, SYNTHETIC_VERIFIED_CLI_VERSION,
    };
    use af_desk_server::providers::{
        ModelOrchestrationQuery, ObservedNativeOrchestrationSignal, OrchestrationTransport,
    };
    use af_protocol::pm_delegation::{
        ModelOrchestrationMode, OrchestrationCapability, OrchestrationEvidenceKind,
    };

    fn query<'a>(
        model_id: &'a str,
        cli_version: Option<&'a str>,
        transport: OrchestrationTransport,
        signal: ObservedNativeOrchestrationSignal,
    ) -> ModelOrchestrationQuery<'a> {
        ModelOrchestrationQuery {
            model_id: Some(model_id),
            resolved_model_id: None,
            cli_version,
            fingerprint_matched: true,
            transport,
            probe_ok: true,
            observed_signal: signal,
        }
    }

    let single = NEW.resolve_model_orchestration(&query(
        SYNTHETIC_SINGLE_MODEL_ID,
        Some(SYNTHETIC_VERIFIED_CLI_VERSION),
        OrchestrationTransport::StreamJson,
        ObservedNativeOrchestrationSignal::None,
    ));
    assert_eq!(
        single.mode,
        ModelOrchestrationMode::SingleAgentHarnessEligible
    );
    assert_eq!(
        single.evidence,
        OrchestrationEvidenceKind::VerifiedDescriptor
    );
    assert!(single.allows_host_exclusive());
    assert!(!single.allows_native_exclusive());

    let swarm = NEW.resolve_model_orchestration(&query(
        SYNTHETIC_SWARM_MODEL_ID,
        Some(SYNTHETIC_VERIFIED_CLI_VERSION),
        OrchestrationTransport::StreamJson,
        ObservedNativeOrchestrationSignal::None,
    ));
    assert_eq!(swarm.mode, ModelOrchestrationMode::NativeSwarm);
    assert!(swarm.allows_native_exclusive());
    assert!(!swarm.allows_host_exclusive());

    let subagents = NEW.resolve_model_orchestration(&query(
        SYNTHETIC_SUBAGENT_MODEL_ID,
        Some(SYNTHETIC_VERIFIED_CLI_VERSION),
        OrchestrationTransport::StreamJson,
        ObservedNativeOrchestrationSignal::None,
    ));
    assert_eq!(subagents.mode, ModelOrchestrationMode::NativeSubagents);
    assert!(subagents.allows_host_exclusive());
    assert!(!subagents.allows_native_exclusive());

    for failing in [
        query(
            SYNTHETIC_MODEL_ID,
            Some(SYNTHETIC_VERIFIED_CLI_VERSION),
            OrchestrationTransport::StreamJson,
            ObservedNativeOrchestrationSignal::None,
        ),
        query(
            "default",
            Some(SYNTHETIC_VERIFIED_CLI_VERSION),
            OrchestrationTransport::StreamJson,
            ObservedNativeOrchestrationSignal::None,
        ),
        query(
            SYNTHETIC_SINGLE_MODEL_ID,
            Some("9.9.9"),
            OrchestrationTransport::StreamJson,
            ObservedNativeOrchestrationSignal::None,
        ),
        query(
            SYNTHETIC_SINGLE_MODEL_ID,
            Some(SYNTHETIC_VERIFIED_CLI_VERSION),
            OrchestrationTransport::AcpStdio,
            ObservedNativeOrchestrationSignal::None,
        ),
        query(
            SYNTHETIC_SINGLE_MODEL_ID,
            Some(SYNTHETIC_VERIFIED_CLI_VERSION),
            OrchestrationTransport::StreamJson,
            ObservedNativeOrchestrationSignal::NativeSwarmObserved,
        ),
        query(
            SYNTHETIC_SINGLE_MODEL_ID,
            Some(SYNTHETIC_VERIFIED_CLI_VERSION),
            OrchestrationTransport::StreamJson,
            ObservedNativeOrchestrationSignal::ProbeFailed,
        ),
    ] {
        assert_eq!(
            NEW.resolve_model_orchestration(&failing),
            OrchestrationCapability::UNKNOWN_FAIL_CLOSED,
            "{failing:?}"
        );
    }

    assert_eq!(
        SupportedProvider::SyntheticLocal.resolve_model_orchestration(&query(
            SYNTHETIC_LOCAL_MODEL_ID,
            Some(SYNTHETIC_VERIFIED_CLI_VERSION),
            OrchestrationTransport::StreamJson,
            ObservedNativeOrchestrationSignal::None,
        )),
        OrchestrationCapability::UNKNOWN_FAIL_CLOSED
    );

    let discovered = with_model_traits(
        NEW,
        vec![
            json!({ "id": SYNTHETIC_SINGLE_MODEL_ID, "cliVersion": SYNTHETIC_VERIFIED_CLI_VERSION }),
            json!({ "id": SYNTHETIC_SWARM_MODEL_ID, "cliVersion": SYNTHETIC_VERIFIED_CLI_VERSION }),
            json!({ "id": SYNTHETIC_MODEL_ID, "cliVersion": SYNTHETIC_VERIFIED_CLI_VERSION }),
        ],
    );
    let d0: OrchestrationCapability =
        serde_json::from_value(discovered[0]["orchestration"].clone()).expect("single");
    let d1: OrchestrationCapability =
        serde_json::from_value(discovered[1]["orchestration"].clone()).expect("swarm");
    let d2: OrchestrationCapability =
        serde_json::from_value(discovered[2]["orchestration"].clone()).expect("unknown");
    assert_eq!(d0.mode, ModelOrchestrationMode::SingleAgentHarnessEligible);
    assert_eq!(d1.mode, ModelOrchestrationMode::NativeSwarm);
    assert_eq!(d2, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);

    let entry_obj = discovered[0].as_object().expect("entry object");
    assert_eq!(
        resolve_model_orchestration_for_entry(NEW, entry_obj, false, true),
        OrchestrationCapability::UNKNOWN_FAIL_CLOSED
    );
}
