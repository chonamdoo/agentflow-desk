use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, DiffScope, RestoreFilesRequest, SessionStatus, WhenBusy,
};
use serde_json::{Value, json};

use super::composer_real_server_journey::http_post_json;
use crate::diff_pane::DiffScopeChoice;
use crate::diff_pane::diff_review::{
    DiffReviewState, DiffSide, ReviewRange, format_review_message,
};
use crate::diff_pane::restore::{RestoreContext, RestoreUiState};

const NAME: &str = "diff_review_restore_real_server_journey";
const WAIT: Duration = Duration::from_secs(20);
const TICK: Duration = Duration::from_millis(25);

struct Server(Mutex<Option<Child>>);

impl Server {
    fn stop(&self) {
        if let Ok(mut slot) = self.0.lock()
            && let Some(mut child) = slot.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn check(passed: bool, label: &str) -> Result<(), String> {
    passed.then_some(()).ok_or_else(|| label.to_string())
}

fn output_of(command: &mut Command) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|err| format!("{command:?}: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "{command:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn git(folder: &Path, args: &[&str]) -> Result<String, String> {
    output_of(
        Command::new("git")
            .current_dir(folder)
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args),
    )
}

fn sqlite(database: &Path, sql: &str) -> Result<String, String> {
    output_of(
        Command::new("sqlite3")
            .args(["-cmd", ".timeout 5000"])
            .arg(database)
            .arg(sql),
    )
}

fn write_provider_stub(root: &Path) -> PathBuf {
    let folder = root.join("bin");
    std::fs::create_dir_all(&folder).expect("create stub folder");
    let stub = folder.join("provider");
    let discovery = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req_1",
            "response": { "models": [{ "value": "stub-model", "displayName": "Stub" }] }
        }
    });
    std::fs::write(
        &stub,
        format!("#!/bin/sh\nread -r line\nprintf '%s\\n' '{discovery}'\n"),
    )
    .expect("write provider stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
    stub
}

fn start_server(root: &Path, token: &str) -> (String, Server) {
    let lock = root.join("lock");
    let data = root.join("data");
    for folder in [&lock, &data] {
        std::fs::create_dir_all(folder).expect("create server folder");
    }
    let stub = write_provider_stub(root);
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", root)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .env("XDG_DATA_HOME", root.join(".local/share"))
        .env("XDG_STATE_HOME", root.join(".local/state"))
        .env("XDG_CACHE_HOME", root.join(".cache"))
        .env("AF_DESK_TEST_HOME", root.join(".af-desk-test"))
        .env(
            "AFDESK_TAILSCALE_BIN",
            "/nonexistent/af-privacy-guard-tailscale",
        )
        .env("AFDESK_TEST", "1")
        .env_remove("AF_BIN")
        .env("AGENT_FLOW_STATE_ROOT", &data)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", &stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &stub)
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent-codex"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent-agy"))
        .env("AFDESK_TOKEN", token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock)
        .arg("--data-dir")
        .arg(&data)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    let url = BufReader::new(stdout)
        .lines()
        .take(40)
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .find(|line| line["ready"] == true)
        .and_then(|line| line["url"].as_str().map(str::to_string))
        .expect("af-desk-server did not report a url");
    (url, Server(Mutex::new(Some(child))))
}

fn created_id(created: &Value) -> String {
    created["sessionId"]
        .as_str()
        .or_else(|| created["session"]["id"].as_str())
        .or_else(|| created["project"]["id"].as_str())
        .or_else(|| created["id"].as_str())
        .unwrap_or_else(|| panic!("no id in {created}"))
        .to_string()
}

fn wait_for_idle(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    session_id: &str,
) -> Result<(), String> {
    let started = Instant::now();
    loop {
        let snap = runtime
            .block_on(client.get_session_snapshot(session_id, None))
            .map_err(|err| err.to_string())?;
        if !matches!(
            snap.session.status,
            SessionStatus::Created
                | SessionStatus::Queued
                | SessionStatus::Starting
                | SessionStatus::Running
        ) {
            return Ok(());
        }
        check(started.elapsed() < WAIT, "session did not return to idle")?;
        std::thread::sleep(TICK);
    }
}

fn run_restore_journey(
    runtime: &Arc<tokio::runtime::Runtime>,
    owner: &DeskClient,
    database: &Path,
    workspace: &Path,
    session_id: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(workspace.join("src")).map_err(|err| err.to_string())?;
    let a_path = workspace.join("src/a.txt");
    let later_path = workspace.join("src/later.txt");

    std::fs::write(&a_path, "v1\n").map_err(|err| err.to_string())?;
    git(workspace, &["add", "src/a.txt"])?;
    git(workspace, &["commit", "-q", "-m", "cp0"])?;
    let cp0_sha = git(workspace, &["rev-parse", "HEAD"])?;
    let cp0_ref = format!("refs/af-checkpoints/{session_id}/0");
    git(workspace, &["update-ref", &cp0_ref, &cp0_sha])?;

    std::fs::write(&a_path, "v2\n").map_err(|err| err.to_string())?;
    git(workspace, &["add", "src/a.txt"])?;
    git(workspace, &["commit", "-q", "-m", "cp1"])?;
    let cp1_sha = git(workspace, &["rev-parse", "HEAD"])?;
    let cp1_ref = format!("refs/af-checkpoints/{session_id}/1");
    git(workspace, &["update-ref", &cp1_ref, &cp1_sha])?;

    std::fs::write(&later_path, "keep-later-file\n").map_err(|err| err.to_string())?;

    let now = "2026-12-27T05:00:00Z";
    let evidence_json = json!({
        "truncated": false,
        "files": [{
            "path": "src/a.txt",
            "action": "edit",
            "state": "applied",
            "additions": 1,
            "deletions": 1,
            "binary": false,
            "patch": "@@ -1,1 +1,1 @@\n-v1\n+v2\n"
        }]
    })
    .to_string()
    .replace('\'', "''");
    let item_data = format!("{{\"text\":\"updated a\",\"fileEvidence\":{evidence_json}}}");
    sqlite(
        database,
        &format!(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, error) VALUES \
             ('{session_id}', 'turn-1', 'thread-1', 'completed', '{now}', '{now}', NULL); \
             INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES \
             ('{session_id}', 'item-1', 'thread-1', 'turn-1', 0, 'assistant_message', 'completed', '{item_data}', '{now}', '{now}'); \
             INSERT INTO checkpoints (session_id, idx, ref, commit_sha, turn_id, created_at) VALUES \
             ('{session_id}', 0, '{cp0_ref}', '{cp0_sha}', NULL, '{now}'), \
             ('{session_id}', 1, '{cp1_ref}', '{cp1_sha}', 'turn-1', '{now}');"
        ),
    )?;

    let diff = runtime
        .block_on(owner.post_session_diff(session_id, &DiffScope::Session))
        .map_err(|err| err.to_string())?;
    let shown_paths: Vec<String> = diff.files.iter().map(|f| f.path.clone()).collect();
    check(
        shown_paths == vec!["src/a.txt".to_string()],
        &format!("expected only src/a.txt in diff, got {shown_paths:?}"),
    )?;

    let mut restore_ui = RestoreUiState::default();
    let ctx = RestoreContext {
        has_session: true,
        connected: true,
        archived: false,
        read_only: false,
        capability_available: true,
        turn_running: false,
        in_flight: false,
        loading: false,
        has_error: false,
        loaded_matches_scope: true,
        scope: DiffScopeChoice::Session,
        selected_turn_id: None,
        file_count: shown_paths.len(),
    };
    restore_ui
        .request_confirm(
            session_id.to_string(),
            1,
            &ctx,
            &diff.turns,
            shown_paths,
            false,
        )
        .map_err(|err| format!("request_confirm failed: {err:?}"))?;
    let (req_sid, req_gen, req) = restore_ui
        .take_confirmed(Some(session_id), 1, &ctx)
        .map_err(|err| format!("take_confirmed failed: {err:?}"))?;
    check(
        req_sid == session_id && req_gen == 1,
        "confirmed identity mismatch",
    )?;
    check(
        req == RestoreFilesRequest::for_session_baseline(vec!["src/a.txt".into()]),
        &format!("restore request must carry explicit shown paths, got {req:?}"),
    )?;

    let restored = runtime
        .block_on(owner.post_session_restore(session_id, &req))
        .map_err(|err| err.to_string())?;
    check(
        restored.restored.contains(&"src/a.txt".to_string()),
        &format!("src/a.txt missing from restored response: {restored:?}"),
    )?;
    check(
        restored.deleted.is_empty(),
        &format!("later-turn file must not be deleted: {restored:?}"),
    )?;
    check(
        std::fs::read_to_string(&a_path).map_err(|e| e.to_string())? == "v1\n",
        "src/a.txt was not restored to v1",
    )?;
    check(
        std::fs::read_to_string(&later_path).map_err(|e| e.to_string())? == "keep-later-file\n",
        "src/later.txt was unexpectedly modified or deleted",
    )?;
    Ok(())
}

fn run_review_send_journey(
    runtime: &Arc<tokio::runtime::Runtime>,
    owner: &DeskClient,
    base_url: &str,
    session_id: &str,
    database: &Path,
) -> Result<(), String> {
    let mut review = DiffReviewState::default();
    review.set_session_context(Some(session_id), Some("proj-1"));
    let (cid, _) = review
        .start_or_update_comment(
            "src/a.txt".into(),
            "session".into(),
            ReviewRange {
                start: 1,
                side: DiffSide::Additions,
                end: 1,
                end_side: DiffSide::Additions,
            },
            vec!["+v2".into()],
            None,
            false,
        )
        .ok_or_else(|| "start_or_update_comment returned None".to_string())?;
    check(
        review.save_comment(&cid, "Keep v1 formatting."),
        "save_comment returned false",
    )?;

    let first_send = review
        .begin_send()
        .ok_or_else(|| "first begin_send returned None".to_string())?;
    let expected_body = format_review_message(&[crate::diff_pane::diff_review::ReviewEntry {
        path: "src/a.txt".into(),
        range: ReviewRange {
            start: 1,
            side: DiffSide::Additions,
            end: 1,
            end_side: DiffSide::Additions,
        },
        quote: vec!["+v2".into()],
        body: "Keep v1 formatting.".into(),
    }]);
    check(
        first_send.message == expected_body,
        "review message format mismatch",
    )?;

    review.finish_send(
        session_id,
        first_send.request_id,
        Err("transport timeout".into()),
    );
    check(
        review.saved_count() == 1,
        "transient failure must preserve saved comment",
    )?;
    let same_key_retry = review
        .begin_send()
        .ok_or_else(|| "same-key retry begin_send returned None".to_string())?;
    check(
        same_key_retry.client_message_id == first_send.client_message_id,
        "transient retry must reuse the exact same clientMessageId",
    )?;

    let bad_client = DeskConfig::new(base_url, "invalid-token-for-failure")
        .and_then(DeskClient::new)
        .map_err(|err| err.to_string())?;
    let fail_err = runtime
        .block_on(bad_client.send_session_message_with_client_id(
            session_id,
            &same_key_retry.message,
            WhenBusy::Queue,
            &same_key_retry.client_message_id,
        ))
        .expect_err("invalid token send must fail")
        .to_string();
    review.finish_send(session_id, same_key_retry.request_id, Err(fail_err));
    check(
        review.saved_count() == 1,
        "401 failure must preserve saved comment",
    )?;

    let retry = review
        .begin_send()
        .ok_or_else(|| "retry begin_send returned None".to_string())?;
    check(
        retry.client_message_id != first_send.client_message_id,
        "401 failure must drop pending clientMessageId so retry mints a fresh id",
    )?;

    let sent = runtime
        .block_on(owner.send_session_message_with_client_id(
            session_id,
            &retry.message,
            WhenBusy::Queue,
            &retry.client_message_id,
        ))
        .map_err(|err| err.to_string())?;
    check(
        sent.is_accepted_delivery(),
        &format!("unexpected send status: {sent:?}"),
    )?;
    review.finish_send(session_id, retry.request_id, Ok(()));
    check(
        review.saved_count() == 0,
        "successful review send must clear sent comment",
    )?;
    wait_for_idle(runtime, owner, session_id)?;

    let duplicate_sent = runtime
        .block_on(owner.send_session_message_with_client_id(
            session_id,
            &retry.message,
            WhenBusy::Queue,
            &retry.client_message_id,
        ))
        .map_err(|err| err.to_string())?;
    check(
        duplicate_sent.duplicate && duplicate_sent.is_accepted_delivery(),
        &format!(
            "duplicate retry after completion must succeed with duplicate=true: {duplicate_sent:?}"
        ),
    )?;

    let recorded = sqlite(
        database,
        &format!(
            "SELECT count(*) FROM events WHERE session_id = '{session_id}' \
             AND payload LIKE '%Keep v1 formatting.%'"
        ),
    )?;
    check(
        recorded.parse::<i64>().unwrap_or(0) == 1,
        &format!(
            "expected exactly 1 recorded review message event after duplicate retry, got {recorded}"
        ),
    )?;
    Ok(())
}

pub fn run() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-{NAME}-{unique}"));
    std::fs::create_dir_all(&root).expect("create temp root");
    let outcome = (|| -> Result<(), String> {
        let token = "diff-review-restore-owner-token-0123456789abcdef".to_string();
        let (base_url, server) = start_server(&root, &token);
        let runtime = Arc::new(tokio::runtime::Runtime::new().map_err(|err| err.to_string())?);
        let owner = DeskConfig::new(&base_url, &token)
            .and_then(DeskClient::new)
            .map_err(|err| err.to_string())?;
        runtime
            .block_on(owner.complete_setup())
            .map_err(|err| err.to_string())?;

        let workspace = root.join("workspace");
        std::fs::create_dir_all(&workspace).map_err(|err| err.to_string())?;
        git(&workspace, &["init", "-q"])?;
        git(&workspace, &["commit", "-q", "--allow-empty", "-m", "init"])?;

        let project = created_id(&http_post_json(
            &base_url,
            &token,
            "/api/projects",
            &json!({ "name": "D28-P3", "source": { "type": "local", "path": workspace } }),
        ));
        let session_id = created_id(&http_post_json(
            &base_url,
            &token,
            "/api/sessions",
            &json!({
                "projectId": project,
                "provider": "claude",
                "role": "agent",
                "title": "D28-P3",
                "purpose": "D28-P3",
                "createWorktree": false
            }),
        ));
        let database = root.join("data/agentflow.db");
        run_restore_journey(&runtime, &owner, &database, &workspace, &session_id)?;
        run_review_send_journey(&runtime, &owner, &base_url, &session_id, &database)?;
        server.stop();
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    if let Err(err) = outcome {
        panic!("{NAME} failed: {err}");
    }
    println!("{NAME}: PASSED");
}
