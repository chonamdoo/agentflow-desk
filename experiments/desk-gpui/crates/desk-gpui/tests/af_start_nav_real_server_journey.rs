#[path = "support/automation_edit_journey.rs"]
mod automation_edit_journey;

use crate::{factory_incidents_pane, ui_components};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AfStartRefusalDiagnostic, AfStartRunOutcome, AfStartRunRequest, DeskClient, DeskConfig,
    HostMode, StartSessionOutcome,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Keystroke, WindowBounds, WindowOptions,
    point, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::LayoutProbe;
use crate::cli::Args;
use crate::features::workflows::af_start_modal::{AfStartClickProbe, AfStartProviderChoice};
use crate::features::workflows::af_workflow_codec::StartRefusalActionKind;
use crate::icons::DeskAssets;
use crate::{CenterMode, DeskApp, ProjectTab, build_app_keybindings};

const DISCOVERED_MODEL: &str = "claude-fable-5-2";
const START_REFUSALS: &str = include_str!("../../../../../design/fixtures/af-start-refusals.json");
const REFUSED_START: &str = "refused-start-";

fn start_refusals() -> Vec<Value> {
    serde_json::from_str(START_REFUSALS).expect("start refusal samples")
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

const UNSEEN_PROVIDER: &str = "provider-from-the-future";

fn write_synthetic_af_cli(
    bin_dir: &Path,
    data_dir: &Path,
    repo_dir: &Path,
    start_marker: &Path,
) -> PathBuf {
    std::fs::create_dir_all(bin_dir).expect("create bin_dir");
    let af_bin = bin_dir.join("af");
    let claude_bin = bin_dir.join("claude");
    let data_dir_str = data_dir.display().to_string();
    let repo_dir_str = repo_dir.display().to_string();
    let start_marker_str = start_marker.display().to_string();
    let refusals_dir = bin_dir.join("start-refusals");
    let refusals_dir_str = refusals_dir.display().to_string();
    std::fs::create_dir_all(&refusals_dir).expect("create start refusals dir");
    for (index, sample) in start_refusals().iter().enumerate() {
        for (name, text) in [
            (
                "out",
                sample["stdout"].as_str().expect("stdout").to_string(),
            ),
            (
                "err",
                sample["stderr"].as_str().expect("stderr").to_string(),
            ),
            ("code", sample["exitCode"].to_string()),
        ] {
            std::fs::write(refusals_dir.join(format!("{index}.{name}")), text)
                .expect("write start refusal");
        }
    }
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{data_dir_str}"}}\n'
  exit 0
fi
if [ "$1" = "host" ] && [ "$2" = "id" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-0000000000aa\n'
  exit 0
fi
if [ "$1" = "project" ] && [ "$2" = "add" ]; then
  sqlite3 "{data_dir_str}/projection.db" "CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT); INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES ('proj-nav-1', '{repo_dir_str}', NULL);"
  printf '{{"project":{{"id":"proj-nav-1","path":"{repo_dir_str}"}},"added":true,"kit":{{"action":"unchanged","version":"2.0.0","capabilities":[]}}}}\n'
  exit 0
fi
if [ "$1" = "install" ]; then
  printf 'af: kit_upgrade_blocked: non-start install route\n' >&2
  exit 78
fi
if [ "$1" = "start" ]; then
  printf '%s\n' "$@" >> "{start_marker_str}"
  case "$*" in
    *journey-start-*)
      while [ "$#" -gt 1 ]; do
        case "$1" in
          --request-id) request="$2" ;;
          --origin) origin="$2" ;;
        esac
        shift
      done
      printf '{{"requested":"%s","origin":"%s","run":"run-%s"}}\n' "$request" "$origin" "$request"
      exit 0
      ;;
    *{REFUSED_START}*)
      all="$*"
      n="${{all##*{REFUSED_START}}}"
      n="${{n%%[!0-9]*}}"
      cat "{refusals_dir_str}/$n.out"
      cat "{refusals_dir_str}/$n.err" >&2
      exit "$(cat "{refusals_dir_str}/$n.code")"
      ;;
    *case-composition-invalid*)
      printf '{{"refused":"composition_invalid","message":"missing deliverable","errors":[{{"code":"missing_deliverable","stage":"implement","message":"missing deliverable"}}]}}\n'
      printf 'af: composition_invalid: missing deliverable\n' >&2
      exit 2
      ;;
    *case-kit-too-old*)
      printf 'af: kit_too_old: kit v1 is too old\n' >&2
      exit 78
      ;;
    *case-secret-shaped*)
      printf '{{"refused":"secret_shaped","message":"secret detected"}}\n'
      printf 'af: secret_shaped: secret detected\n' >&2
      exit 2
      ;;
    *case-other-exit-78*)
      printf 'af: some_other_failure: relay offline\n' >&2
      exit 78
      ;;
    *case-other-exit-2*)
      printf 'af: missing_spec: spec path required\n' >&2
      exit 2
      ;;
    *)
      printf '{{"refused":"kit_upgrade_blocked","message":"project has 1 unfinished run(s) running an older kit (run-legacy-1)"}}\n'
      printf 'af: kit_upgrade_blocked: project has 1 unfinished run(s) running an older kit (run-legacy-1)\n' >&2
      exit 78
      ;;
  esac
fi
if [ "$1" = "cost" ]; then
  cat "{data_dir_str}/cost.json"
  exit $?
fi
if [ "$1" = "status" ]; then
  case "$*" in
    *--all*) printf '{{"schema":"af-board/1","projects":[{{"id":"proj-nav-1","path":"{repo_dir_str}","board":{{"cards":[],"runs":[],"requests":[]}}}}]}}\n' ;;
    *) printf '{{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}}\n' ;;
  esac
  exit 0
fi
if [ "$1" = "board" ]; then
  printf '{{"projects":[]}}\n'
  exit 0
fi
exit 0
"#,
    );
    std::fs::write(&af_bin, script).expect("write synthetic af script");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755)).expect("chmod af");
    let discovery = json!({
        "type": "control_response",
        "response": {
            "subtype": "success", "request_id": "req_1",
            "response": { "models": [{ "value": DISCOVERED_MODEL, "displayName": "Journey Claude" }] }
        }
    });
    std::fs::write(
        &claude_bin,
        format!("#!/bin/sh\nread -r line\nprintf '%s\\n' '{discovery}'\n"),
    )
    .expect("write synthetic claude");
    std::fs::set_permissions(&claude_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude");
    std::fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
            "providers": {
                "claude": { "path": claude_bin.display().to_string() }
            }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");
    af_bin
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    af_bin: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = crate::test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", data_dir)
        .env("AF_DESK_HOME", data_dir)
        .env("AF_BIN", af_bin)
        .env(
            "AFDESK_TEST_DISCOVERY_BIN_CLAUDE",
            af_bin.with_file_name("claude"),
        )
        .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
        .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
        .env("HOME", fake_host_home)
        .env("PATH", incident_values::path_with_fake_gh(root))
        .env("AFDESK_TEST_GH_BIN", incident_values::fake_gh())
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(
        n > 0,
        "af-desk-server exited before emitting ready JSON line"
    );
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON line");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, ChildGuard(Some(child)))
}

fn seed_project_and_verify_server_refusal(
    rt: &tokio::runtime::Runtime,
    base_url: &str,
    token: &str,
    repo_dir: &Path,
) -> DeskClient {
    rt.block_on(async {
        let health = DeskClient::probe_health(base_url)
            .await
            .expect("probe_health");
        assert!(health.ok, "af-desk-server health not ok: {health:?}");

        let client = DeskClient::new(DeskConfig::new(base_url, token).expect("DeskConfig"))
            .expect("DeskClient");
        let repo_str = repo_dir.to_str().expect("repo_dir utf8");
        client
            .add_project_by_path_detailed(repo_str)
            .await
            .expect("register project via /api/af/project-add");

        let start_req = |task: &str| AfStartRunRequest {
            project: "proj-nav-1".to_string(),
            title: "preflight refusal check".to_string(),
            provider: "claude".to_string(),
            task: task.to_string(),
            composition: Some("core-stage1".to_string()),
            model: None,
            effort: None,
            managed: None,
            allow_dirty: None,
            reuse_existing_worktree: None,
            no_approval: None,
        };

        let install_res = client
            .install_project_kit("proj-nav-1")
            .await
            .expect("non-start /api/af/install must remain HTTP 200");
        assert_eq!(install_res.code, 78);

        let comp_invalid = client
            .start_af_run(&start_req("case-composition-invalid"))
            .await
            .expect("composition_invalid outcome");
        assert!(
            matches!(
                comp_invalid,
                AfStartRunOutcome::Refused {
                    status: 422,
                    diagnostic: AfStartRefusalDiagnostic::CompositionInvalid { exit_code: 2, .. },
                    ..
                }
            ),
            "expected 422 CompositionInvalid, got {comp_invalid:?}"
        );

        let kit_too_old = client
            .start_af_run(&start_req("case-kit-too-old"))
            .await
            .expect("kit_too_old outcome");
        assert!(
            matches!(
                kit_too_old,
                AfStartRunOutcome::Refused {
                    status: 409,
                    diagnostic: AfStartRefusalDiagnostic::KitTooOld { exit_code: 78, .. },
                    ..
                }
            ),
            "expected 409 KitTooOld, got {kit_too_old:?}"
        );

        let secret_shaped = client
            .start_af_run(&start_req("case-secret-shaped"))
            .await
            .expect("secret_shaped outcome must remain 200 envelope");
        assert!(
            matches!(
                secret_shaped,
                AfStartRunOutcome::Started(ref op)
                    if op.code == 2 && op.stdout.contains("\"secret_shaped\"")
            ),
            "expected 200 Started(op) for secret_shaped, got {secret_shaped:?}"
        );

        let other_78 = client
            .start_af_run(&start_req("case-other-exit-78"))
            .await
            .expect("other exit 78 must remain 200 envelope");
        assert!(
            matches!(
                other_78,
                AfStartRunOutcome::Started(ref op)
                    if op.code == 78 && op.stderr.contains("some_other_failure")
            ),
            "expected 200 Started(op) for non-matching exit 78, got {other_78:?}"
        );

        let other_2 = client
            .start_af_run(&start_req("case-other-exit-2"))
            .await
            .expect("other exit 2 must remain 200 envelope");
        assert!(
            matches!(
                other_2,
                AfStartRunOutcome::Started(ref op)
                    if op.code == 2 && op.stderr.contains("missing_spec")
            ),
            "expected 200 Started(op) for non-matching exit 2, got {other_2:?}"
        );

        let direct = client
            .start_af_run(&start_req("verify 409 kit_upgrade_blocked"))
            .await
            .expect("start_af_run refusal outcome");
        assert!(
            matches!(
                direct,
                AfStartRunOutcome::Refused {
                    status: 409,
                    diagnostic: AfStartRefusalDiagnostic::KitUpgradeBlocked { exit_code: 78, .. },
                    ..
                }
            ),
            "expected 409 KitUpgradeBlocked from real af-desk-server, got {direct:?}"
        );

        let team_yaml_path = repo_dir.join(".agent-flow/team.yaml");
        if let Some(parent) = team_yaml_path.parent() {
            std::fs::create_dir_all(parent).expect("create .agent-flow dir");
        }
        std::fs::write(
            &team_yaml_path,
            "schema: 1\ncomposition:\n  id: bugfix\n  version: 1\n",
        )
        .expect("write valid team.yaml pin");
        let pinned_list = client
            .list_af_compositions("proj-nav-1")
            .await
            .expect("list_af_compositions with team pin");
        assert!(
            matches!(
                pinned_list.pinned_composition,
                Some(desk_protocol::AfTeamCompositionPin::Id {
                    ref id,
                    version: 1,
                    routable: true,
                    ..
                }) if id == "bugfix"
            ),
            "expected id team pin from real server, got {:?}",
            pinned_list.pinned_composition
        );
        let core_item = pinned_list
            .builtins
            .iter()
            .find(|item| item.id == "core-stage1")
            .expect("core-stage1 item");
        assert!(core_item.is_blocked_by_team_pin());
        assert!(!core_item.is_selectable());
        let bugfix_item = pinned_list
            .builtins
            .iter()
            .find(|item| item.id == "bugfix")
            .expect("bugfix item");
        assert!(bugfix_item.pinned);
        assert!(bugfix_item.is_selectable());
        assert!(!bugfix_item.is_blocked_by_team_pin());

        std::fs::write(&team_yaml_path, "schema: 2\n").expect("write invalid team.yaml pin");
        let invalid_list = client
            .list_af_compositions("proj-nav-1")
            .await
            .expect("list_af_compositions with invalid team pin");
        assert!(
            matches!(
                invalid_list.pinned_composition,
                Some(desk_protocol::AfTeamCompositionPin::Invalid {
                    routable: false,
                    ..
                })
            ),
            "expected invalid team pin from real server, got {:?}",
            invalid_list.pinned_composition
        );
        std::fs::write(
            &team_yaml_path,
            "schema: 1\ncomposition:\n  id: parallel\n  version: 2\n",
        )
        .expect("write unavailable parallel@2 pin");
        let unavailable_list = client
            .list_af_compositions("proj-nav-1")
            .await
            .expect("list_af_compositions with unavailable version pin");
        assert!(
            matches!(
                unavailable_list.pinned_composition,
                Some(desk_protocol::AfTeamCompositionPin::Id {
                    ref id,
                    version: 2,
                    selector: None,
                    routable: false,
                    reason: Some(_),
                    ..
                }) if id == "parallel"
            ),
            "expected unavailable id pin with selector=None from real server, got {:?}",
            unavailable_list.pinned_composition
        );
        std::fs::remove_file(&team_yaml_path).expect("remove temporary team.yaml");
        let cleared_list = client
            .list_af_compositions("proj-nav-1")
            .await
            .expect("list_af_compositions after removing team.yaml");
        assert!(
            cleared_list.pinned_composition.is_none(),
            "expected no team pin after cleanup, got {:?}",
            cleared_list.pinned_composition
        );
        let doc_stage1 = cleared_list
            .builtins
            .iter()
            .find(|item| item.id == "doc-stage1")
            .expect("doc-stage1 builtin from real server");
        assert!(doc_stage1.cloneable);
        assert!(
            !doc_stage1
                .yaml
                .as_deref()
                .unwrap_or_default()
                .contains("doc_gates")
        );
        assert!(
            doc_stage1
                .clone_yaml
                .as_deref()
                .unwrap_or_default()
                .contains("findings: {kind: findings, phase: verifying, doc_gates: true}")
        );
        let figure_out = cleared_list
            .builtins
            .iter()
            .find(|item| item.id == "figure-out")
            .expect("figure-out builtin from real server");
        assert!(figure_out.cloneable);
        assert!(figure_out.clone_yaml.is_none());
        assert_eq!(
            cleared_list.kit.supports_custom_report_workflows,
            cleared_list
                .kit
                .capabilities
                .iter()
                .any(|c| c == "afdesk/12")
        );
        let mut delegate_state = crate::bot_delegate_af::DelegateAfState::default();
        delegate_state.sync_projects(
            vec![crate::bot_delegate_af::DelegateAfProjectOption {
                id: "proj-nav-1".to_string(),
                name: "Nav".to_string(),
            }],
            None,
            false,
        );
        let (_, req_gen) = delegate_state.begin_compositions_load("proj-nav-1");
        assert!(delegate_state.apply_compositions_result(
            0,
            req_gen,
            "proj-nav-1",
            Ok(cleared_list.clone()),
        ));
        let expected_customs = cleared_list
            .customs
            .iter()
            .filter(|item| {
                item.valid
                    && cleared_list.kit.supports_custom_workflows
                    && (item.disposition != Some(desk_protocol::AfCompositionDisposition::Report)
                        || cleared_list.kit.supports_custom_report_workflows)
            })
            .count();
        let expected_builtins = cleared_list
            .builtins
            .iter()
            .filter(|item| item.valid)
            .count();
        assert_eq!(
            delegate_state.compositions.len(),
            expected_builtins + expected_customs
        );
        client
    })
}

async fn prepare_factory_throttle(client: &DeskClient, data_dir: &Path) {
    let pid = "proj-nav-1";
    let write_cost = |usd: Option<f64>, missing: u32| {
        let cost = json!({
            "format": "af-cost/1", "by": "run", "groups": [],
            "summary": { "usd": usd, "usd_missing": missing }
        });
        let next = data_dir.join("next-cost.json");
        std::fs::write(&next, cost.to_string()).expect("write fake af cost");
        std::fs::rename(next, data_dir.join("cost.json")).expect("publish fake af cost");
    };
    write_cost(Some(12.5), 0);
    client
        .patch_settings(&json!({"factory": {"enabled": true}}))
        .await
        .expect("enable factory");
    client
        .update_project_vision(pid, "# Vision\nTrack daily spend", None)
        .await
        .expect("set vision");
    client
        .set_project_autonomy(
            pid,
            &json!({"mode":"software_factory","limits":{"dailyBudgetUsd":25}}),
        )
        .await
        .expect("enable budgeted factory");
    client
        .trigger_factory_control(pid, "factory/tick", None)
        .await
        .expect("verified cost pass");
    let state = client
        .get_factory_state(pid)
        .await
        .expect("read verified factory cost");
    assert_eq!(
        state.loop_state.as_ref().and_then(|l| l.spend_today_usd()),
        Some(12.5),
        "{state:?}"
    );
    assert!(state.start_throttle.is_none());
    assert!(state.worker_refusal.is_none());
    queue_factory_item(data_dir, pid);
    exec_sqlite(
        data_dir,
        &format!("UPDATE projects SET default_provider = '{UNSEEN_PROVIDER}' WHERE id = '{pid}';"),
        "seed unregistered default provider",
    );
    write_cost(None, 1);
    client
        .trigger_factory_control(pid, "factory/tick", None)
        .await
        .expect("unknown cost pass");
}

fn exec_sqlite(data_dir: &Path, sql: &str, label: &str) {
    let status = Command::new("sqlite3")
        .arg("-cmd")
        .arg(".timeout 5000")
        .arg(data_dir.join("agentflow.db"))
        .arg(sql)
        .status()
        .expect("run sqlite3");
    assert!(status.success(), "{label}: {status}");
}

fn queue_factory_item(data_dir: &Path, project_id: &str) {
    let item = json!({
        "id": "item-refused",
        "issue": {
            "repo": "acme/demo", "number": 7, "title": "Waiting work",
            "author": "owner", "labels": [], "created_at": 1_764_892_800
        },
        "work_type": "bug",
        "trust": "trusted",
        "last_request_id": "req-refused",
        "data": { "stage": "queued", "request_id": "req-refused" }
    });
    let sql = format!(
        "INSERT INTO factory_items (id, project_id, stage, work_key, item, created_at, updated_at) \
         VALUES ('item-refused', '{project_id}', 'queued', 'issue:acme/demo#7', '{item}', \
         '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z');"
    );
    exec_sqlite(data_dir, &sql, "seed queued factory item");
}

fn post_json(base_url: &str, token: &str, path: &str, body: &Value) -> (String, Value) {
    let addr = base_url
        .strip_prefix("http://")
        .unwrap()
        .trim_end_matches('/');
    let payload = body.to_string();
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .unwrap();
    let mut response = String::new();
    std::io::Read::read_to_string(&mut stream, &mut response).unwrap();
    let (head, raw_body) = response
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("invalid HTTP response for {path}: {response}"));
    let status_line = head.lines().next().unwrap_or("").to_string();
    assert!(
        status_line.contains(" 200 ") || status_line.contains(" 201 "),
        "{response}"
    );
    let parsed = serde_json::from_str(raw_body)
        .unwrap_or_else(|err| panic!("invalid JSON for {path}: {err}: {response}"));
    (status_line, parsed)
}

fn create_project_chat(base_url: &str, token: &str, title: String) -> String {
    let (status_line, created) = post_json(
        base_url,
        token,
        "/api/sessions",
        &json!({
            "projectId": "proj-nav-1",
            "provider": "claude",
            "role": "agent",
            "title": title,
            "createWorktree": false
        }),
    );
    assert!(
        status_line.contains(" 201 ") || status_line.contains(" 200 "),
        "create project chat failed: {status_line}: {created}"
    );
    let outcome: StartSessionOutcome = serde_json::from_value(created.clone())
        .unwrap_or_else(|err| panic!("invalid StartSessionOutcome: {err}: {created}"));
    let StartSessionOutcome::Started { session_id, .. } = outcome else {
        panic!("project chat was not created: {outcome:?}");
    };
    session_id
}

async fn seed_project_archive(client: &DeskClient, base_url: &str, token: &str) -> String {
    let first = create_project_chat(
        base_url,
        token,
        "한글로 길게 기록한 프로젝트 결정 사항 ".repeat(4),
    );
    client.archive_session(&first, false).await.unwrap();
    for i in 1..=100 {
        let sid = create_project_chat(base_url, token, format!("최근 대화 {i}"));
        client.archive_session(&sid, false).await.unwrap();
    }
    let snapshot = client.get_snapshot().await.unwrap();
    assert!(!snapshot.sessions.iter().any(|s| s.id == first));
    first
}

fn restore_from_other_client(base_url: &str, token: &str, sid: &str) {
    let (status_line, body) = post_json(
        base_url,
        token,
        &format!("/api/sessions/{sid}/unarchive"),
        &json!({}),
    );
    assert!(status_line.contains(" 200 "), "{status_line}: {body}");
}

async fn verify_project_archive(
    cx: &mut gpui::AsyncApp,
    app: &gpui::Entity<DeskApp>,
    win: AnyWindowHandle,
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    base_url: &str,
    token: &str,
    first: &str,
) {
    win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
        app.read(cx).project_archive_focus.focus(window);
    })
    .unwrap();
    let key = |cx: &mut gpui::AsyncApp, name: &str| {
        win.update(cx, |_, window, cx| {
            window.draw(cx).clear();
            window.dispatch_keystroke(Keystroke::parse(name).unwrap(), cx);
        })
        .unwrap();
    };
    key(cx, "enter");
    wait_for_ui(cx, "all three project archive pages", |cx| {
        app.read_with(cx, |app, cx| {
            app.show_global_search_modal
                && app.global_search_modal.read(cx).directory_count() == Some(101)
        })
        .unwrap()
    })
    .await;
    key(cx, "end");
    key(cx, "escape");
    wait_for_ui(cx, "archive closed without selecting", |cx| {
        app.read_with(cx, |app, _| !app.show_global_search_modal)
            .unwrap()
    })
    .await;
    win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
        let app = app.read(cx);
        assert!(app.project_archive_focus.is_focused(window));
        assert_ne!(app.active_session_id.as_deref(), Some(first));
    })
    .unwrap();
    key(cx, "space");
    wait_for_ui(cx, "reopened project archive", |cx| {
        app.read_with(cx, |app, cx| {
            app.global_search_modal.read(cx).directory_count() == Some(101)
        })
        .unwrap()
    })
    .await;
    key(cx, "end");
    key(cx, "enter");
    wait_for_ui(cx, "oldest archived chat loaded from the server", |cx| {
        app.read_with(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            !app.show_global_search_modal
                && app.project_tab == ProjectTab::Chat
                && app.active_session_id.as_deref() == Some(first)
                && pane.displayed_session_id.as_deref() == Some(first)
                && pane.session_title.contains("프로젝트 결정 사항")
                && pane.is_session_archived()
                && !pane.can_send()
        })
        .unwrap()
    })
    .await;
    let fresh = create_project_chat(base_url, token, "현재 대화".into());
    wait_for_ui(cx, "live project chat after archive selection", |cx| {
        app.read_with(cx, |app, cx| {
            app.task_pane
                .read(cx)
                .sessions
                .iter()
                .any(|s| s.id == fresh)
        })
        .unwrap()
    })
    .await;
    win.update(cx, |_, window, cx| {
        window.draw(cx).clear();
        let app = app.read(cx);
        assert_eq!(app.active_session_id.as_deref(), Some(first));
        let pane = app.thread_pane.read(cx);
        assert_eq!(pane.displayed_session_id.as_deref(), Some(first));
        assert!(!pane.can_send());
    })
    .unwrap();
    let saved = runtime
        .block_on(client.get_session_snapshot(first, None))
        .unwrap();
    assert!(saved.session.archived_at.is_some());
    assert!(saved.turns.is_empty());
}

async fn wait_for_ui(
    cx: &mut gpui::AsyncApp,
    description: &str,
    mut ready: impl FnMut(&gpui::AsyncApp) -> bool,
) {
    let started = Instant::now();
    while !ready(cx) {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "timed out waiting for {description}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

fn trigger_rendered_click(
    win: AnyWindowHandle,
    layout_probe: &LayoutProbe,
    click_probe: &AfStartClickProbe,
    element_id: &'static str,
    cx: &mut App,
) {
    let bounds = *layout_probe
        .lock()
        .expect("layout probe")
        .get(element_id)
        .unwrap_or_else(|| panic!("{element_id} bounds not captured during render"));
    assert!(
        f32::from(bounds.size.width) > 0.0
            && f32::from(bounds.size.height) > 0.0
            && f32::from(bounds.right()) <= 1280.0
            && f32::from(bounds.bottom()) <= 800.0,
        "invalid bounds for {element_id}: {bounds:?}"
    );
    let handler = click_probe
        .borrow()
        .get(element_id)
        .cloned()
        .unwrap_or_else(|| panic!("{element_id} on_click handler not captured during render"));
    win.update(cx, |_, window, cx| {
        handler(window, cx);
    })
    .unwrap_or_else(|err| panic!("invoke on_click handler for {element_id}: {err:?}"));
}

async fn submit_start_title(
    cx: &mut gpui::AsyncApp,
    app_entity: &gpui::Entity<DeskApp>,
    any_win: AnyWindowHandle,
    probe: &LayoutProbe,
    click_probe: &AfStartClickProbe,
    title: &str,
) {
    app_entity
        .update(cx, |app, cx| {
            app.af_start_modal.update(cx, |modal, cx| {
                let end = modal.state.title_composer.text().encode_utf16().count();
                modal
                    .state
                    .title_composer
                    .replace_text_in_range(Some(0..end), title);
                assert_eq!(modal.state.title_composer.text(), title);
                cx.notify();
            })
        })
        .expect("write start title");
    any_win
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .expect("draw start modal");
    cx.update(|cx| trigger_rendered_click(any_win, probe, click_probe, "af-start-submit", cx))
        .expect("submit start modal");
}

async fn verify_refused_starts(
    cx: &mut gpui::AsyncApp,
    app_entity: &gpui::Entity<DeskApp>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    any_win: AnyWindowHandle,
    probe: &LayoutProbe,
    click_probe: &AfStartClickProbe,
) {
    let started_notice = Some(("새 작업을 시작했습니다.".to_string(), false));
    app_entity
        .update(cx, |app, _| app.action_notice = None)
        .expect("clear earlier notice");
    ui_tx
        .send(BackendMsg::OpenAfStartModal {
            project_id: "proj-nav-1".into(),
        })
        .await
        .expect("open start modal");
    wait_for_ui(cx, "open start modal for refused starts", |cx| {
        app_entity
            .read_with(cx, |app, _| app.show_af_start_modal)
            .unwrap()
    })
    .await;
    app_entity
        .update(cx, |app, cx| {
            app.af_start_modal.update(cx, |modal, _| {
                modal
                    .state
                    .select_provider(AfStartProviderChoice::Provider("codex".into()));
            })
        })
        .expect("select provider");

    for (index, sample) in start_refusals().iter().enumerate() {
        let name = &sample["name"];
        let raw = sample["stderr"].as_str().expect("stderr").trim();
        let title = format!("{REFUSED_START}{index}");
        submit_start_title(cx, app_entity, any_win, probe, click_probe, &title).await;
        wait_for_ui(cx, &format!("answer to the refused start: {name}"), |cx| {
            app_entity
                .read_with(cx, |app, cx| {
                    !app.show_af_start_modal
                        || app
                            .af_start_modal
                            .read(cx)
                            .state
                            .refusal_banner
                            .as_ref()
                            .is_some_and(|banner| banner.raw_detail.contains(raw))
                })
                .unwrap()
        })
        .await;
        app_entity
            .read_with(cx, |app, cx| {
                assert!(
                    app.show_af_start_modal,
                    "a refused start closed the modal: {name}"
                );
                assert_ne!(app.action_notice, started_notice, "{name}");
                let state = &app.af_start_modal.read(cx).state;
                assert_eq!(state.title_composer.text(), title, "{name}");
                let banner = state.refusal_banner.as_ref().expect("refusal banner");
                match sample["shows"].as_str() {
                    Some(text) => assert_eq!(banner.summary_ko, text, "{name}"),
                    None => assert_eq!(banner.finding_summaries_ko, [raw], "{name}"),
                }
            })
            .expect("read refused start");
    }

    submit_start_title(
        cx,
        app_entity,
        any_win,
        probe,
        click_probe,
        "journey-start-after-refusals",
    )
    .await;
    wait_for_ui(cx, "a normal start after refusals closes the modal", |cx| {
        app_entity
            .read_with(cx, |app, _| !app.show_af_start_modal)
            .unwrap()
    })
    .await;
    app_entity
        .read_with(cx, |app, _| {
            assert_eq!(app.action_notice, started_notice);
        })
        .expect("read started notice");
}

async fn verify_start_modes(
    cx: &mut gpui::AsyncApp,
    app_entity: &gpui::Entity<DeskApp>,
    ui_tx: &async_channel::Sender<BackendMsg>,
    any_win: AnyWindowHandle,
    probe: &LayoutProbe,
    click_probe: &AfStartClickProbe,
    marker_path: &Path,
) {
    for provider in ["claude", "codex"] {
        if let Err(error) = std::fs::remove_file(marker_path) {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        }
        ui_tx
            .send(BackendMsg::OpenAfStartModal {
                project_id: "proj-nav-1".into(),
            })
            .await
            .expect("open start modal");
        wait_for_ui(cx, "open start modal", |cx| {
            app_entity
                .read_with(cx, |app, _| app.show_af_start_modal)
                .unwrap()
        })
        .await;
        let title = format!("journey-start-{provider}");
        let managed = provider == "claude";
        app_entity
            .update(cx, |app, cx| {
                app.af_start_modal.update(cx, |modal, cx| {
                    let state = &mut modal.state;
                    let choice = AfStartProviderChoice::Provider(provider.into());
                    assert!(state.available_provider_choices().contains(&choice));
                    state.select_provider(choice);
                    let models = state.available_models();
                    if managed {
                        let claude = state
                            .picker_providers
                            .iter()
                            .find(|p| p.id == "claude")
                            .expect("snapshot Claude");
                        assert_eq!(claude.discovery_status.as_deref(), Some("live"));
                        assert!(
                            models.iter().any(|model| model.id == DISCOVERED_MODEL),
                            "{models:?}"
                        );
                        state.select_model(Some(DISCOVERED_MODEL.into()));
                    } else {
                        assert!(models.is_empty(), "{models:?}");
                    }
                    state.title_composer.replace_text_in_range(None, &title);
                    let request = state.build_request().expect("build modal request");
                    assert_eq!(
                        request.model.as_deref(),
                        managed.then_some(DISCOVERED_MODEL)
                    );
                    assert_eq!(request.managed, managed.then_some(true));
                    cx.notify();
                })
            })
            .expect("select provider and model");
        if managed {
            let original = app_entity
                .update(cx, |app, cx| {
                    app.af_start_modal.update(cx, |modal, cx| {
                        let original = modal.state.picker_providers.clone();
                        let mut refreshed = original.clone();
                        let provider = refreshed.iter_mut().find(|p| p.id == "claude").unwrap();
                        provider.models.retain(|m| m.id != DISCOVERED_MODEL);
                        modal.state.set_picker_providers(refreshed);
                        cx.notify();
                        original
                    })
                })
                .expect("refresh provider catalog");
            any_win
                .update(cx, |_, window, cx| window.draw(cx).clear())
                .unwrap();
            cx.update(|cx| {
                trigger_rendered_click(any_win, probe, click_probe, "af-start-submit", cx)
            })
            .expect("submit removed model");
            app_entity
                .update(cx, |app, cx| {
                    assert!(app.show_af_start_modal);
                    app.af_start_modal.update(cx, |modal, cx| {
                        assert_eq!(
                            modal.state.validation_error_ko.as_deref(),
                            Some(crate::model_picker::RESELECT_MODEL_KO)
                        );
                        assert_eq!(modal.state.title_composer.text(), title);
                        assert!(!modal.state.submitting);
                        assert!(!marker_path.exists());
                        modal.state.set_picker_providers(original);
                        cx.notify();
                    });
                })
                .expect("restore catalog without user selection");
            any_win
                .update(cx, |_, window, cx| window.draw(cx).clear())
                .unwrap();
            cx.update(|cx| {
                trigger_rendered_click(any_win, probe, click_probe, "af-start-submit", cx)
            })
            .expect("submit after automatic catalog restoration");
            app_entity
                .update(cx, |app, cx| {
                    assert!(app.show_af_start_modal);
                    app.af_start_modal.update(cx, |modal, cx| {
                        assert!(!marker_path.exists());
                        assert!(!modal.state.submitting);
                        assert_eq!(modal.state.title_composer.text(), title);
                        assert_eq!(
                            modal.state.validation_error_ko.as_deref(),
                            Some(crate::model_picker::RESELECT_MODEL_KO)
                        );
                        modal.state.select_model(Some(DISCOVERED_MODEL.into()));
                        cx.notify();
                    });
                })
                .expect("reselect after refusal");
        }
        any_win
            .update(cx, |_, window, cx| window.draw(cx).clear())
            .expect("draw start modal");
        cx.update(|cx| trigger_rendered_click(any_win, probe, click_probe, "af-start-submit", cx))
            .expect("submit start modal");
        wait_for_ui(cx, "successful start closes modal", |cx| {
            app_entity
                .read_with(cx, |app, _| !app.show_af_start_modal)
                .unwrap()
        })
        .await;
        let log = std::fs::read_to_string(marker_path).expect("read fake af arguments");
        let argv: Vec<_> = log.lines().collect();
        assert_eq!(argv.iter().filter(|arg| **arg == "start").count(), 1);
        assert!(
            argv.windows(2).any(|pair| pair == ["--title", &title]),
            "{argv:?}"
        );
        assert!(
            argv.windows(2).any(|pair| pair == ["--provider", provider]),
            "{argv:?}"
        );
        assert_eq!(argv.contains(&"--managed"), managed, "{argv:?}");
        if managed {
            assert!(
                argv.windows(2)
                    .any(|pair| pair == ["--model", &format!("worker=claude:{DISCOVERED_MODEL}")]),
                "{argv:?}"
            );
        } else {
            assert!(!argv.contains(&"--model"), "{argv:?}");
        }
    }
}

async fn verify_wave2_2368_live_server(client: &DeskClient, session_id: &str) {
    let upcoming = client
        .list_upcoming_automations()
        .await
        .expect("list_upcoming_automations");
    assert!(
        upcoming.is_array(),
        "upcoming must be JSON array: {upcoming}"
    );

    let created = client
        .create_automation(&desk_protocol::CreateAutomationRequest {
            name: "Wave2 2368 Check".to_string(),
            description: None,
            enabled: true,
            trigger: json!({ "type": "manual" }),
            action: json!({ "type": "prompt", "prompt": "check" }),
            target: json!({}),
            guards: json!({}),
            work_key: None,
        })
        .await
        .expect("create_automation");
    let fetched = client
        .get_automation(&created.id)
        .await
        .expect("get_automation");
    assert_eq!(fetched.id, created.id);
    assert_eq!(fetched.name, "Wave2 2368 Check");
    let run_out = client
        .run_automation(&created.id)
        .await
        .expect("run_automation");
    assert!(
        run_out.is_object(),
        "run_automation must return JSON object: {run_out}"
    );
    let del_out = client
        .delete_automation(&created.id)
        .await
        .expect("delete_automation");
    assert!(
        del_out.is_object(),
        "delete_automation must return JSON object: {del_out}"
    );

    let wi = client
        .get_session_work_items(session_id)
        .await
        .expect("get_session_work_items");
    assert!(wi.work_items.is_empty());

    let comp = client
        .get_af_composition("proj-nav-1", "core-stage1")
        .await
        .expect("get_af_composition");
    assert_eq!(comp.project, "proj-nav-1");
    assert_eq!(comp.item.id, "core-stage1");

    let issues = client
        .list_project_github_issues_response("proj-nav-1")
        .await
        .expect("list_project_github_issues_response");
    let prs = client
        .list_project_github_prs_response("proj-nav-1")
        .await
        .expect("list_project_github_prs_response");
    assert!(issues.issues.is_empty());
    assert!(prs.prs.is_empty());

    let draft_err = client
        .get_incident_draft("missing-draft-2368")
        .await
        .unwrap_err();
    assert!(
        matches!(
            draft_err,
            desk_protocol::DeskError::HttpStatus { status: 404, .. }
        ),
        "expected 404 draft_not_found, got {draft_err:?}"
    );

    let lesson_del = client
        .delete_factory_lesson("proj-nav-1", "missing-lesson-2368")
        .await
        .expect("delete_factory_lesson");
    assert_eq!(lesson_del.get("ok").and_then(Value::as_bool), Some(false));

    let net_before = client
        .get_network_status()
        .await
        .expect("get_network_status");
    let net_after = client
        .set_network_enabled(net_before.enabled)
        .await
        .expect("set_network_enabled");
    assert_eq!(net_after.enabled, net_before.enabled);
}

async fn verify_wave3_2373_live_server(client: &DeskClient) {
    let progress = client
        .list_harness_progress(None, None)
        .await
        .expect("list_harness_progress");
    assert_eq!(progress.schema, 1);

    let materials = client
        .list_project_materials("proj-nav-1", None, Some(10))
        .await
        .expect("list_project_materials");
    assert_eq!(materials.project_id, "proj-nav-1");

    let actions_err = client.list_personal_actions().await.unwrap_err();
    assert!(
        matches!(
            &actions_err,
            desk_protocol::DeskError::HttpStatus { status: 503, message }
                if message.contains("capability_unavailable")
                    && message.contains("personal_assist.action")
                    && message.contains("disabled")
        ),
        "expected personal_assist.action to be refused before a connection exists, got {actions_err:?}"
    );

    let dash_err = client
        .get_bot_dashboard("missing-bot-2373")
        .await
        .unwrap_err();
    assert!(
        matches!(
            dash_err,
            desk_protocol::DeskError::HttpStatus { status: 404, .. }
        ),
        "expected 404 for missing bot dashboard, got {dash_err:?}"
    );

    let mem_err = client
        .list_bot_memory("missing-bot-2373", true)
        .await
        .unwrap_err();
    assert!(
        matches!(
            mem_err,
            desk_protocol::DeskError::HttpStatus { status: 404, .. }
        ),
        "expected 404 for missing bot memory, got {mem_err:?}"
    );

    let chk_err = client
        .get_bot_result_checklist("missing-bot-2373", "blk-1")
        .await
        .unwrap_err();
    assert!(
        matches!(
            chk_err,
            desk_protocol::DeskError::HttpStatus { status: 404, .. }
        ),
        "expected 404 for missing bot checklist, got {chk_err:?}"
    );
}

async fn verify_issue_2561_live_server(
    client: &DeskClient,
    base_url: &str,
    token: &str,
    repo_dir: &Path,
) {
    let created = client
        .create_bot(&desk_protocol::CreateBotRequest {
            slug: "bot-2561-wire".to_string(),
            display_name: "Issue 2561 Wire Check".to_string(),
            kind: "worker".to_string(),
            role: "research_watch".to_string(),
            autonomy_level: 1,
            execution_mode: Some("single_pass".to_string()),
            ..Default::default()
        })
        .await
        .expect("create bot for #2561");
    let bot_id = created.bot_id.clone();

    let (genui_status, genui_created) = post_json(
        base_url,
        token,
        &format!("/api/bots/{bot_id}/genui"),
        &json!({
            "blockId": "blk-choice-2561",
            "kind": "choice_list",
            "title": "선택 카드",
            "payload": {
                "options": [
                    { "id": "opt-a", "title": "안 A" },
                    { "id": "opt-b", "title": "   " }
                ]
            }
        }),
    );
    assert!(
        genui_status.contains("201") || genui_status.contains("200"),
        "expected choice block create success, got {genui_status}: {genui_created}"
    );
    let choice_values = json!({ "selected": "opt-a", "label": "안 A" });
    let submitted = client
        .submit_bot_genui(&bot_id, "blk-choice-2561", choice_values)
        .await
        .expect("submit choice card");
    assert_eq!(submitted.block_id, "blk-choice-2561");
    let blocks = client.list_bot_genui(&bot_id).await.expect("list genui");
    let saved_choice = blocks
        .iter()
        .find(|b| b.block_id == "blk-choice-2561")
        .expect("saved choice block");
    assert_eq!(saved_choice.status, "submitted");
    assert_eq!(
        saved_choice
            .submitted_values
            .as_ref()
            .and_then(|v| v.get("selected"))
            .and_then(Value::as_str),
        Some("opt-a")
    );
    let dup_err = client
        .submit_bot_genui(&bot_id, "blk-choice-2561", json!({ "selected": "opt-b" }))
        .await
        .unwrap_err();
    assert!(
        matches!(
            dup_err,
            desk_protocol::DeskError::HttpStatus { status: 409, .. }
        ),
        "expected 409 on re-submitting choice card, got {dup_err:?}"
    );

    let patched = client
        .patch_bot(
            &bot_id,
            &desk_protocol::BotPatchRequest {
                execution_mode: Some("rewrite_and_execute".to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("patch execution_mode");
    assert_eq!(
        patched.execution_mode.as_deref(),
        Some("rewrite_and_execute")
    );

    let toggled_on = client
        .patch_bot_result_checklist_item(&bot_id, "blk-2561", "item-1", true, None)
        .await
        .expect("patch checklist item true");
    assert!(!toggled_on.is_run_done_truth);
    assert!(!toggled_on.creates_approval);
    assert!(
        toggled_on
            .items
            .iter()
            .any(|it| it.item_id == "item-1" && it.checked)
    );

    let loaded = client
        .get_bot_result_checklist(&bot_id, "blk-2561")
        .await
        .expect("get persisted checklist");
    assert!(!loaded.is_run_done_truth);
    assert!(!loaded.creates_approval);
    assert!(
        loaded
            .items
            .iter()
            .any(|it| it.item_id == "item-1" && it.checked)
    );

    let toggled_off = client
        .patch_bot_result_checklist_item(&bot_id, "blk-2561", "item-1", false, None)
        .await
        .expect("patch checklist item false");
    assert!(
        toggled_off
            .items
            .iter()
            .any(|it| it.item_id == "item-1" && !it.checked)
    );

    let docs_dir = repo_dir.join("docs");
    std::fs::create_dir_all(&docs_dir).expect("create docs dir");
    std::fs::write(
        docs_dir.join("note-2561.md"),
        "# Event Note\nCheck agenda items before launch.\n",
    )
    .expect("write material file");
    let materials = client
        .list_project_materials("proj-nav-1", Some("note-2561"), Some(10))
        .await
        .expect("list real project material");
    let item = materials
        .items
        .iter()
        .find(|m| m.rel_path.ends_with("note-2561.md"))
        .expect("find note-2561.md material");
    let detail = client
        .get_project_material("proj-nav-1", &item.material_id, true)
        .await
        .expect("validate material forSend");
    assert_eq!(detail.item.sha256, item.sha256);

    let forged_err = client
        .send_bot_message_request(
            &bot_id,
            &desk_protocol::BotChatSendRequest {
                content: "summarize note".to_string(),
                prompt: Some("summarize note".to_string()),
                text: None,
                conversation_id: None,
                client_message_id: Some("msg-2561-forged".to_string()),
                deep_drill: None,
                attachments: Vec::new(),
                material_ref: Some(desk_protocol::parity::ProjectMaterialRef {
                    id: item.material_id.clone(),
                    project_id: "proj-nav-1".to_string(),
                    sha256: item.sha256.clone(),
                    kind: "code".to_string(),
                }),
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            forged_err,
            desk_protocol::DeskError::HttpStatus { status: 409, .. }
        ),
        "expected 409 material_version_mismatch on forged kind, got {forged_err:?}"
    );

    let mat_err = client
        .send_bot_message_request(
            &bot_id,
            &desk_protocol::BotChatSendRequest {
                content: "check material".to_string(),
                prompt: Some("check material".to_string()),
                text: None,
                conversation_id: None,
                client_message_id: Some("msg-2561-mat".to_string()),
                deep_drill: None,
                attachments: Vec::new(),
                material_ref: Some(desk_protocol::parity::ProjectMaterialRef {
                    id: "nonexistent-material".to_string(),
                    project_id: "proj-nav-1".to_string(),
                    sha256: "0".repeat(64),
                    kind: "document".to_string(),
                }),
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            mat_err,
            desk_protocol::DeskError::HttpStatus {
                status: 403 | 409 | 410 | 503,
                ..
            }
        ),
        "expected server material_ref rejection, got {mat_err:?}"
    );

    client
        .ensure_project_pm("proj-nav-1")
        .await
        .expect("ensure_project_pm");
    let snap = client.get_snapshot().await.expect("get_snapshot");
    let pm_sid = snap
        .sessions
        .iter()
        .find(|s| {
            s.role == "pm"
                && s.project_id.as_deref() == Some("proj-nav-1")
                && s.archived_at.is_none()
        })
        .map(|s| s.id.clone())
        .expect("find active PM session");
    let new_pm_sid = client
        .start_fresh_project_pm("proj-nav-1", &pm_sid)
        .await
        .expect("start_fresh_project_pm")
        .expect("new PM session id");
    assert_ne!(new_pm_sid, pm_sid);
}

#[path = "support/incident_values.rs"]
pub(crate) mod incident_values;

async fn verify_factory_readouts(
    cx: &mut gpui::AsyncApp,
    runtime: Arc<tokio::runtime::Runtime>,
    client: DeskClient,
    bounds: Bounds<gpui::Pixels>,
) {
    let labels = ui_components::ChildLayoutProbe::default();
    let connected = client.clone();
    let server = incident_values::Server {
        client,
        runtime: Arc::clone(&runtime),
    };
    let factory_win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| {
                let stop =
                    cx.new(|_| ui_components::factory_stop::FactoryStopControl::new(|_| true));
                cx.new(|cx| {
                    let mut pane =
                        factory_incidents_pane::FactoryIncidentsPane::new(cx, runtime, stop);
                    pane.layout_probe = Some(labels.clone());
                    pane.set_context(
                        Some(connected),
                        Some("proj-nav-1".into()),
                        None,
                        Some("software_factory"),
                        cx,
                    );
                    pane
                })
            },
        )
        .expect("open real-server factory pane");
    wait_for_ui(cx, "factory state from DeskClient", |cx| {
        factory_win
            .read_with(cx, |pane, _| pane.factory_state().is_some())
            .unwrap()
    })
    .await;
    factory_win
        .read_with(cx, |pane, _| {
            let state = pane.factory_state().expect("decoded factory state");
            let throttle = state.start_throttle.as_ref().expect("cost throttled");
            assert_eq!(throttle.reason.as_str(), "cost_unknown");
            assert_eq!(throttle.detail.as_deref(), Some("usd_missing"));
            assert_eq!(
                state.loop_state.as_ref().and_then(|l| l.spend_today_usd()),
                Some(12.5)
            );
            assert_eq!(pane.spend_today_usd(), None);
            let refusal = state.worker_refusal.as_ref().expect("worker refused");
            assert_eq!(refusal.code, "unknown_provider");
            assert_eq!(refusal.provider.as_deref(), Some(UNSEEN_PROVIDER));
        })
        .expect("check decoded throttle and stale spend");
    labels.borrow_mut().clear();
    let factory_handle: AnyWindowHandle = factory_win.into();
    factory_handle
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .expect("draw factory");
    for expected in [
        "fi-start-throttle:비용을 확인하지 못해 새 실행 시작을 멈춤 (cost_unknown) usd_missing",
        "fi-spend-today-readout:오늘 사용 · 비용 미확인",
        "fi-worker-refusal:새 작업을 시작하지 않아요. 등록되지 않은 프로바이더예요: provider-from-the-future. 다른 프로바이더를 골라 주세요.",
    ] {
        assert!(
            labels.borrow().iter().any(|(text, bounds)| text == expected
                && bounds.size.width > px(0.)
                && bounds.size.height > px(0.)),
            "missing rendered {expected}: {:?}",
            labels.borrow()
        );
    }
    let live_caps = server
        .runtime
        .block_on(server.client.get_snapshot())
        .expect("fetch live capabilities snapshot")
        .capabilities;
    assert!(
        live_caps.is_some(),
        "real af-desk-server snapshot must include capabilities"
    );
    assert!(
        !desk_protocol::is_capability_available(
            live_caps.as_ref(),
            desk_protocol::CapabilityId::AfIncidentPublish,
        ),
        "real af-desk-server must report af.incident_publish unavailable"
    );
    factory_win
        .update(cx, |pane, _, cx| {
            pane.set_capabilities(None, cx);
            assert!(!pane.incident_publish_supported());
            pane.set_capabilities(live_caps.clone(), cx);
            assert!(!pane.incident_publish_supported());
        })
        .expect("apply live server capabilities to factory pane");
    incident_values::verify(cx, factory_win, &server).await;
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-start-nav-journey-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    let repo_dir = root.join("repo");
    let bin_dir = root.join("bin");
    let start_marker = root.join("af-start-called.txt");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_host_home).expect("create fake_host_home");
    std::fs::create_dir_all(&repo_dir).expect("create repo_dir");

    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let af_bin = write_synthetic_af_cli(&bin_dir, &data_dir, &repo_dir, &start_marker);
    let token = "af-start-nav-real-server-token-0123456789abcdef";
    let (base_url, server_guard) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, &af_bin, token);
    let server_guard = Arc::new(Mutex::new(Some(server_guard)));
    let panic_server_guard = Arc::clone(&server_guard);
    let panic_tmp_guard = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut guard) = panic_server_guard.lock() {
            drop(guard.take());
        }
        if let Ok(mut guard) = panic_tmp_guard.lock() {
            drop(guard.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let client = seed_project_and_verify_server_refusal(&runtime, &base_url, token, &repo_dir);
    let _ = std::fs::remove_file(&start_marker);

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx.clone()));
    runtime
        .block_on(client.refresh_provider_models("claude"))
        .expect("discover Claude models");
    runtime.block_on(prepare_factory_throttle(&client, &data_dir));
    let oldest_archive = runtime.block_on(seed_project_archive(&client, &base_url, token));
    backend.connect_client(client.clone());
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
            let probe: LayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let click_probe: AfStartClickProbe = Default::default();
            let backend_win = Arc::clone(&backend);
            let bench_win = Arc::clone(&bench);
            let args_win = args.clone();
            let ui_rx_win = ui_rx.clone();
            let probe_win = Arc::clone(&probe);
            let click_probe_win = click_probe.clone();

            let app_entity_slot = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_entity_slot);

            let win = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        let entity = cx.new(|cx| {
                            let app = DeskApp::new(
                                window,
                                cx,
                                &args_win,
                                backend_win,
                                bench_win,
                                ui_rx_win,
                                None,
                                ConnectionMode::Local {
                                    is_standalone: true,
                                    identity: None,
                                },
                                Some(HostMode::Normal),
                                None,
                            );
                            app.af_start_modal.update(cx, |modal, _| {
                                modal.layout_probe = Some(probe_win);
                                modal.click_probe = Some(click_probe_win);
                            });
                            app
                        });
                        *app_slot_init.lock().expect("app_slot") = Some(entity.clone());
                        entity
                    },
                )
                .expect("open hidden DeskApp window");

            let app_entity = app_entity_slot
                .lock()
                .expect("app_slot")
                .take()
                .expect("DeskApp entity");
            let server_guard_exit = Arc::clone(&server_guard);
            let tmp_guard_exit = Arc::clone(&tmp_guard);
            let marker_path = start_marker.clone();
            let ui_tx_flow = ui_tx.clone();

            cx.spawn(async move |cx| {
                let any_win: AnyWindowHandle = win.into();

                let hydrate_deadline = Instant::now();
                loop {
                    let has_proj = app_entity
                        .read_with(cx, |app, _| app.has_project("proj-nav-1"))
                        .expect("read projects");
                    if has_proj {
                        break;
                    }
                    assert!(
                        hydrate_deadline.elapsed() < Duration::from_secs(10),
                        "DeskApp did not hydrate proj-nav-1 from isolated af-desk-server within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                let _ = ui_tx_flow.try_send(BackendMsg::SelectProject("proj-nav-1".to_string()));
                let select_deadline = Instant::now();
                loop {
                    let ready = app_entity
                        .read_with(cx, |app, _| {
                            app.center_mode == CenterMode::Project
                                && app.project_tab == ProjectTab::Chat
                                && app.active_project_id.as_deref() == Some("proj-nav-1")
                        })
                        .expect("read selected project");
                    if ready {
                        break;
                    }
                    assert!(
                        select_deadline.elapsed() < Duration::from_secs(5),
                        "SelectProject did not switch DeskApp to Project/Chat"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-nav-1".to_string(),
                });
                let open1_deadline = Instant::now();
                loop {
                    let open = app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .expect("read modal open 1");
                    if open {
                        break;
                    }
                    assert!(open1_deadline.elapsed() < Duration::from_secs(5));
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                probe.lock().expect("probe").clear();
                click_probe.borrow_mut().clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw open modal 1");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-cancel",
                        cx,
                    );
                })
                .expect("click af-start-cancel");

                let close1_deadline = Instant::now();
                loop {
                    let closed = app_entity
                        .read_with(cx, |app, _| !app.show_af_start_modal)
                        .expect("read modal close 1");
                    if closed {
                        break;
                    }
                    assert!(
                        close1_deadline.elapsed() < Duration::from_secs(5),
                        "clicking af-start-cancel did not close modal"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(!app.show_af_start_modal);
                        assert_eq!(app.center_mode, CenterMode::Project);
                        assert_eq!(app.project_tab, ProjectTab::Chat);
                    })
                    .expect("verify cancel preserves Chat tab");

                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-nav-1".to_string(),
                });
                let open2_deadline = Instant::now();
                loop {
                    let open = app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .expect("read modal open 2");
                    if open {
                        break;
                    }
                    assert!(open2_deadline.elapsed() < Duration::from_secs(5));
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                app_entity
                    .update(cx, |app, cx| {
                        app.af_start_modal.update(cx, |modal, cx| {
                            modal
                                .state
                                .title_composer
                                .replace_text_in_range(None, "실서버 거절 전환 검증");
                            cx.notify();
                        });
                    })
                    .expect("populate AfStartTaskModal title");

                probe.lock().expect("probe").clear();
                click_probe.borrow_mut().clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw open modal 2 with unsupported default provider");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-submit",
                        cx,
                    );
                })
                .expect("click af-start-submit while default provider unsupported");
                app_entity
                    .read_with(cx, |app, cx| {
                        let st = &app.af_start_modal.read(cx).state;
                        assert!(!st.submitting);
                        assert_eq!(
                            st.active_provider_unsupported_title_ko(),
                            "기본 제공자 미지원"
                        );
                        assert!(st.active_provider_unsupported_reason_ko().is_some());
                        assert!(st.validation_error_ko.is_some());
                        assert!(!marker_path.is_file());
                    })
                    .expect("verify unsupported default provider blocks start");

                app_entity
                    .update(cx, |app, cx| {
                        app.af_start_modal.update(cx, |modal, cx| {
                            modal
                                .state
                                .select_provider(AfStartProviderChoice::Provider(
                                    "claude".to_string(),
                                ));
                            cx.notify();
                        });
                    })
                    .expect("select supported provider claude");

                probe.lock().expect("probe").clear();
                click_probe.borrow_mut().clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw open modal 2");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-submit",
                        cx,
                    );
                })
                .expect("click af-start-submit");

                let refusal_deadline = Instant::now();
                loop {
                    let got_refusal = app_entity
                        .read_with(cx, |app, cx| {
                            let st = &app.af_start_modal.read(cx).state;
                            !st.submitting && st.refusal_banner.is_some()
                        })
                        .expect("read refusal banner");
                    if got_refusal {
                        break;
                    }
                    assert!(
                        refusal_deadline.elapsed() < Duration::from_secs(10),
                        "real af-desk-server did not return refusal banner within 10s"
                    );
                    cx.background_executor().timer(Duration::from_millis(20)).await;
                }

                assert!(
                    marker_path.is_file(),
                    "synthetic af start was not actually invoked by af-desk-server"
                );
                app_entity
                    .read_with(cx, |app, cx| {
                        assert!(
                            app.show_af_start_modal,
                            "modal must stay open when 409 KitUpgradeBlocked is returned"
                        );
                        assert_eq!(
                            app.project_tab,
                            ProjectTab::Chat,
                            "before clicking refusal CTA, active tab must still be Chat"
                        );
                        let banner = app
                            .af_start_modal
                            .read(cx)
                            .state
                            .refusal_banner
                            .as_ref()
                            .expect("refusal banner present");
                        assert_eq!(banner.action_kind, StartRefusalActionKind::OpenTasksPr);
                        assert_eq!(banner.action_label_ko, Some("작업 · PR 보기"));
                    })
                    .expect("assert pre-click refusal state");

                probe.lock().expect("probe").clear();
                click_probe.borrow_mut().clear();
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw refusal banner with CTA");
                cx.update(|cx| {
                    trigger_rendered_click(
                        any_win,
                        &probe,
                        &click_probe,
                        "af-start-refusal-action",
                        cx,
                    );
                })
                .expect("click real GPUI #af-start-refusal-action button");

                let nav_deadline = Instant::now();
                loop {
                    let closed = app_entity
                        .read_with(cx, |app, _| !app.show_af_start_modal)
                        .expect("read modal close after CTA click");
                    if closed {
                        break;
                    }
                    assert!(
                        nav_deadline.elapsed() < Duration::from_secs(5),
                        "clicking #af-start-refusal-action did not close AfStartTaskModal"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }

                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                    })
                    .expect("draw TasksPr tab after refusal CTA");
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(!app.show_af_start_modal);
                        assert_eq!(app.center_mode, CenterMode::Project);
                        assert_eq!(
                            app.project_tab,
                            ProjectTab::TasksPr,
                            "clicking #af-start-refusal-action must switch active tab to TasksPr"
                        );
                        assert_eq!(app.active_project_id.as_deref(), Some("proj-nav-1"));
                    })
                    .expect("assert TasksPr tab after refusal CTA click");

                app_entity
                    .update(cx, |app, cx| {
                        app.project_tab = ProjectTab::Qa;
                        cx.notify();
                    })
                    .expect("switch to Qa tab before Escape test");
                let _ = ui_tx_flow.try_send(BackendMsg::OpenAfStartModal {
                    project_id: "proj-nav-1".to_string(),
                });
                let open3_deadline = Instant::now();
                loop {
                    let open = app_entity
                        .read_with(cx, |app, _| app.show_af_start_modal)
                        .expect("read modal open 3");
                    if open {
                        break;
                    }
                    assert!(open3_deadline.elapsed() < Duration::from_secs(5));
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }
                any_win
                    .update(cx, |_, window, cx| {
                        window.draw(cx).clear();
                        app_entity.read(cx).af_start_modal.read(cx).focus(window);
                        window.dispatch_keystroke(
                            Keystroke::parse("escape").expect("parse escape"),
                            cx,
                        );
                    })
                    .expect("dispatch Escape on AfStartTaskModal");

                let esc_deadline = Instant::now();
                loop {
                    let closed = app_entity
                        .read_with(cx, |app, _| !app.show_af_start_modal)
                        .expect("read modal close after Escape");
                    if closed {
                        break;
                    }
                    assert!(
                        esc_deadline.elapsed() < Duration::from_secs(5),
                        "Escape did not close AfStartTaskModal"
                    );
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                }
                app_entity
                    .read_with(cx, |app, _| {
                        assert!(!app.show_af_start_modal);
                        assert_eq!(
                            app.project_tab,
                            ProjectTab::Qa,
                            "Escape close must preserve prior Qa tab"
                        );
                    })
                    .expect("verify Escape preserves prior Qa tab");

                verify_start_modes(cx, &app_entity, &ui_tx_flow, any_win, &probe, &click_probe, &marker_path).await;
                verify_refused_starts(cx, &app_entity, &ui_tx_flow, any_win, &probe, &click_probe).await;
                verify_project_archive(cx, &app_entity, any_win, &runtime, &client, &base_url, token, &oldest_archive).await;
                restore_from_other_client(&base_url, token, &oldest_archive);
                wait_for_ui(cx, "remote restore re-enables the displayed conversation", |cx| {
                    app_entity.read_with(cx, |app, cx| {
                        let pane = app.thread_pane.read(cx);
                        pane.session_id.as_ref() == Some(&oldest_archive) && pane.controls_ready()
                    }).unwrap()
                }).await;
                runtime.block_on(verify_wave2_2368_live_server(&client, &oldest_archive));
                automation_edit_journey::verify(cx, &app_entity, any_win, &client, &runtime).await;
                runtime.block_on(verify_wave3_2373_live_server(&client));
                runtime.block_on(verify_issue_2561_live_server(&client, &base_url, token, &repo_dir));
                verify_factory_readouts(cx, runtime, client, bounds).await;
                backend.shutdown();
                if let Ok(mut guard) = server_guard_exit.lock() {
                    drop(guard.take());
                }
                if let Ok(mut guard) = tmp_guard_exit.lock() {
                    drop(guard.take());
                }
                println!(
                    "af_start_nav_real_server_journey: PASSED project=proj-nav-1 cta_clicked=true tasks_pr_active=true normal_close_preserved=true claude_managed=true codex_host=true startThrottle=cost_unknown spend_hidden=true"
                );
                std::process::exit(0);
            })
            .detach();
        });
}
