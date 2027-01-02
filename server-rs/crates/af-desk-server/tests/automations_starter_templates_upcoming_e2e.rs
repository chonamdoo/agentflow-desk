use af_desk_db::write::AutomationRunSpec;
use af_desk_server::automation_engine::{
    AutomationRuntime, AutomationSchedulerState, dispatch_automation_event,
    run_automation_scheduler_tick,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::power_gate::{FakePowerStateProvider, PowerGate};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;

const TOKEN: &str = "w7a-automations-test-token";
static SEQ: AtomicUsize = AtomicUsize::new(1);

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
    root: PathBuf,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-auto-w7a-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("mkdir lock home");
        fs::create_dir_all(&data_dir).expect("mkdir data dir");
        fs::create_dir_all(&discovery_home).expect("mkdir discovery home");
        fs::create_dir_all(&discovery_bin).expect("mkdir discovery bin");
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle"),
            ),
            version: "0.7.10-w7a".to_string(),
            instance_id: format!("w7a-{label}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
        let fake_cli = root.join("fake-provider-cli.sh");
        let script = "#!/bin/sh\n\
            case \"$*\" in *--input-format*) ;; *) /bin/cat >/dev/null ;; esac\n\
            printf '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"fake-auto-1\"}\\n'\n\
            printf '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"fake-auto-1\",\"result\":\"ok\"}\\n'\n";
        fs::write(&fake_cli, script).expect("write fake provider cli");
        fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755))
            .expect("chmod fake provider cli");
        server.set_test_provider_bin(Some(fake_cli));
        Self {
            server,
            data_dir,
            root,
        }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn send_raw(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Bytes) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("serialize body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, bytes)
}

async fn req_json(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let (status, bytes) = send_raw(port, token, method, path, body).await;
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn create_project(h: &Harness, name: &str, kind: &str) -> String {
    let dir = h.root.join(format!("repo-{name}"));
    fs::create_dir_all(dir.join(".git")).expect("create .git");
    let (status, body) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/projects",
        Some(&json!({
            "name": name,
            "path": dir.display().to_string(),
            "kind": kind,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create project {name}: {body}");
    body["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string()
}

#[tokio::test]
async fn t1_templates_catalog_and_template_id_create_contract() {
    let h = Harness::start("templates").await;

    let (head_status, head_bytes) =
        send_raw(h.port(), TOKEN, "HEAD", "/api/automations/templates", None).await;
    assert_eq!(head_status, StatusCode::OK);
    assert!(head_bytes.is_empty(), "HEAD body must be empty");

    let (status, templates) =
        req_json(h.port(), TOKEN, "GET", "/api/automations/templates", None).await;
    assert_eq!(status, StatusCode::OK, "{templates}");
    let arr = templates.as_array().expect("templates array");
    assert_eq!(arr.len(), 7, "expected 7 builtin templates: {templates}");

    for id in [
        "security-audit",
        "dependency-updates",
        "test-coverage",
        "refactor-sweep",
        "ui-review",
        "issue-triage",
        "stale-pr-follow-up",
    ] {
        let tmpl = arr
            .iter()
            .find(|t| t["id"] == id)
            .unwrap_or_else(|| panic!("missing builtin template {id}"));
        assert_eq!(tmpl["source"], "builtin");
        assert!(tmpl["path"].is_null());
        assert!(tmpl["name"].is_string());
        assert!(tmpl["trigger"]["type"].is_string());
        assert!(tmpl["action"]["type"].is_string());
        assert!(tmpl["guards"]["overlapPolicy"].is_string());
        assert_eq!(tmpl["workKey"], format!("automation:{id}"));
        assert!(tmpl["starter"].is_boolean());
        assert!(tmpl["requiresGithub"].is_boolean());
        if id == "test-coverage" {
            assert_eq!(
                tmpl["starter"], false,
                "test-coverage must be excluded from starter set"
            );
        }
        if id == "issue-triage" {
            assert_eq!(
                tmpl["action"]["policy"]["comment"], false,
                "issue-triage builtin template must default comment to false"
            );
        }
    }

    let auto_dir = h.data_dir.join("automations");
    fs::create_dir_all(&auto_dir).expect("mkdir automations");
    fs::write(
        auto_dir.join("nightly-lint.md"),
        "---\nname: Nightly lint\ndescription: Global lint sweep\ntrigger:\n  type: cron\n  expression: \"15 2 * * *\"\n---\nRun lint checks for {{project.name}}.\n",
    )
    .expect("write global md");

    #[cfg(unix)]
    {
        let outside = h.root.join("outside.md");
        fs::write(
            &outside,
            "---\nname: Escaped\ntrigger:\n  type: manual\n---\nNoop.\n",
        )
        .expect("write outside");
        std::os::unix::fs::symlink(&outside, auto_dir.join("escaped.md")).expect("symlink");
    }

    let (status, custom_list) =
        req_json(h.port(), TOKEN, "GET", "/api/automations/templates", None).await;
    assert_eq!(status, StatusCode::OK);
    let custom_arr = custom_list.as_array().expect("custom array");
    let custom = custom_arr
        .iter()
        .find(|t| t["id"] == "nightly-lint")
        .expect("global_file template loaded");
    assert_eq!(custom["source"], "global_file");
    assert!(custom["path"].as_str().is_some());
    assert_eq!(custom["trigger"]["expression"], "15 2 * * *");
    assert!(!custom_arr.iter().any(|t| t["id"] == "escaped"));

    let pid = create_project(&h, "tmpl-proj", "local").await;
    let (status, created) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "templateId": "security-audit",
            "projectId": pid,
            "enabled": true,
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "create from templateId: {created}"
    );
    assert_eq!(created["templateId"], "security-audit");
    assert_eq!(created["name"], "Security audit");
    assert_eq!(created["enabled"], true);
    assert_eq!(created["trigger"]["expression"], "0 3 * * 1");
    assert_eq!(created["target"]["projectId"], pid);

    let (status, manual_tc) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "templateId": "test-coverage",
            "projectId": pid,
            "enabled": false,
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "manual create from test-coverage: {manual_tc}"
    );
    assert_eq!(manual_tc["templateId"], "test-coverage");
    assert_eq!(manual_tc["enabled"], false);

    let (status, missing) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "templateId": "does-not-exist",
            "projectId": pid,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    assert_eq!(missing["error"]["code"], "template_not_found");

    h.shutdown().await;
}

#[tokio::test]
async fn t2_starter_set_filters_github_is_idempotent_and_enforces_auth_and_routes() {
    let h = Harness::start("starter").await;

    let local_pid = create_project(&h, "local-one", "local").await;
    let github_pid = create_project(&h, "gh-one", "github").await;

    let (status, local_res) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/projects/{local_pid}/automations/starter"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "local starter: {local_res}");
    let local_items = local_res["automations"]
        .as_array()
        .expect("local automations array");
    let local_tids: Vec<&str> = local_items
        .iter()
        .filter_map(|a| a["templateId"].as_str())
        .collect();
    assert_eq!(local_tids, vec!["security-audit", "dependency-updates"]);
    assert!(local_items.iter().all(|a| a["enabled"] == false));
    assert!(
        local_items
            .iter()
            .all(|a| a["target"] == json!({ "type": "project", "projectId": local_pid }))
    );

    let first_ids: Vec<String> = local_items
        .iter()
        .map(|a| a["id"].as_str().expect("id").to_string())
        .collect();

    let (status, re_enabled) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/projects/{local_pid}/automations/starter"),
        Some(&json!({ "enable": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "idempotent starter: {re_enabled}");
    let second_items = re_enabled["automations"]
        .as_array()
        .expect("re-enabled array");
    let second_ids: Vec<String> = second_items
        .iter()
        .map(|a| a["id"].as_str().expect("id").to_string())
        .collect();
    assert_eq!(first_ids, second_ids, "must reuse existing starter ids");
    assert!(second_items.iter().all(|a| a["enabled"] == true));

    let (status, keep_enabled) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/projects/{local_pid}/automations/starter"),
        Some(&json!({ "enable": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "keep enabled: {keep_enabled}");
    let kept_items = keep_enabled["automations"].as_array().expect("kept array");
    assert!(kept_items.iter().all(|a| a["enabled"] == true));

    let (status, gh_res) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/projects/{github_pid}/automations/starter"),
        Some(&json!({ "enable": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "github starter: {gh_res}");
    let gh_items = gh_res["automations"].as_array().expect("github array");
    let gh_tids: Vec<&str> = gh_items
        .iter()
        .filter_map(|a| a["templateId"].as_str())
        .collect();
    assert_eq!(
        gh_tids,
        vec![
            "security-audit",
            "dependency-updates",
            "issue-triage",
            "stale-pr-follow-up",
        ]
    );
    assert!(gh_items.iter().all(|a| a["enabled"] == true));
    let gh_triage = gh_items
        .iter()
        .find(|a| a["templateId"] == "issue-triage")
        .expect("github issue-triage starter");
    assert_eq!(gh_triage["action"]["policy"]["comment"], false);

    let (status, not_found_proj) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/projects/nonexistent-project-id/automations/starter",
        Some(&json!({ "enable": true })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{not_found_proj}");
    assert_eq!(not_found_proj["error"]["code"], "project_not_found");

    for bad_path in [
        "/api/projects//automations/starter",
        "/api/projects/a/b/automations/starter",
    ] {
        let (status, err_body) =
            req_json(h.port(), TOKEN, "POST", bad_path, Some(&json!({}))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad_path}: {err_body}");
        assert_eq!(err_body["error"]["code"], "not_found");
    }

    let (st, pair_code) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/network/mobile-pair",
        Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pair_code}");
    let (st, exch) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/auth/pair/exchange",
        Some(&json!({ "code": pair_code["code"], "deviceName": "ReadonlyPhone" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exch}");
    let ro_token = exch["sessionToken"].as_str().expect("ro token");

    let (status, forbidden) = req_json(
        h.port(),
        ro_token,
        "POST",
        &format!("/api/projects/{local_pid}/automations/starter"),
        Some(&json!({ "enable": true })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{forbidden}");

    h.shutdown().await;
}

#[tokio::test]
async fn registered_project_reuses_automation_settings_targets_and_runs() {
    let h = Harness::start("registered-project").await;
    let stored = create_project(&h, "before-registration", "local").await;
    let state = h.server.state();
    let db = state.db.as_ref().expect("db");
    db.set_project_automation_settings(&stored, false)
        .expect("disable stored project");
    let path = db.get_project(&stored).expect("stored project").path;
    let projection = af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir);
    let project = json!({"id":"af-registered","path":path,"board":{"runs":[]}});
    projection
        .apply_snapshot_value(&json!({"schema":"af-board/1","projects":[project]}))
        .expect("register existing project");
    let settings = "/api/projects/af-registered/automations/settings";
    let (status, before) = req_json(h.port(), TOKEN, "GET", settings, None).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(
        before,
        json!({"projectId":"af-registered", "enabled":false})
    );
    let (status, after) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        settings,
        Some(&json!({"enabled":true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["projectId"], "af-registered");
    assert_eq!(
        db.get_project_automation_settings(&stored)
            .expect("retained settings")["enabled"],
        true
    );

    let (status, starter) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/projects/af-registered/automations/starter",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{starter}");
    let auto = &starter["automations"][0];
    assert_eq!(auto["enabled"], false);
    assert_eq!(auto["target"]["projectId"], "af-registered");
    let id = auto["id"].as_str().expect("starter id");
    assert_eq!(
        db.get_automation(id).expect("stored starter").target["projectId"],
        stored
    );
    let run = db
        .create_automation_run(id, Some(&stored))
        .expect("stored run");
    let (status, list) = req_json(
        h.port(),
        TOKEN,
        "GET",
        "/api/automations?projectId=af-registered",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let item = list["automations"]
        .as_array()
        .expect("automation list")
        .iter()
        .find(|item| item["automation"]["id"] == id)
        .expect("registered starter");
    assert_eq!(item["automation"]["target"]["projectId"], "af-registered");
    assert_eq!(item["states"][0]["projectId"], "af-registered");
    assert_eq!(item["lastRun"]["id"], run.id);
    assert_eq!(item["lastRun"]["projectId"], "af-registered");
    assert_eq!(item["lastRun"]["scope"]["projectId"], "af-registered");

    let (status, prefs) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/settings",
        Some(&json!({"automations":{"enabled":true}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prefs}");
    let (status, snapshot) = req_json(h.port(), TOKEN, "GET", "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    let target = snapshot["automations"]
        .as_array()
        .expect("snapshot automations")
        .iter()
        .find(|item| item["id"] == id)
        .expect("retained automation");
    assert_eq!(target["target"]["projectId"], "af-registered");

    projection
        .apply_snapshot_value(&json!({"schema":"af-board/1","projects":[
            project, {"id":"af-duplicate","path":path,"board":{"runs":[]}}
        ]}))
        .expect("ambiguous registration");
    let (status, error) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        settings,
        Some(&json!({"enabled":false})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(
        db.get_project_automation_settings(&stored)
            .expect("unchanged settings")["enabled"],
        true
    );
    h.shutdown().await;
}

#[tokio::test]
async fn t3_upcoming_runs_respects_switches_pause_skip_next_filter_and_sort() {
    let h = Harness::start("upcoming").await;
    let p1 = create_project(&h, "proj-alpha", "local").await;
    let p2 = create_project(&h, "proj-beta", "local").await;

    let (st, fast_auto) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Fast Sweep",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Fast" },
            "target": { "type": "project", "projectId": p1 },
            "workKey": "automation:fast-sweep",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{fast_auto}");
    let fast_id = fast_auto["id"].as_str().expect("fast id").to_string();

    let (st, hourly_auto) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Hourly Beta",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "0 * * * *" },
            "action": { "type": "start_session", "prompt": "Hourly" },
            "target": { "type": "project", "projectId": p2 },
            "workKey": "automation:hourly-beta",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{hourly_auto}");
    let hourly_id = hourly_auto["id"].as_str().expect("hourly id").to_string();

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Disabled Cron",
            "enabled": false,
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Off" },
            "target": { "type": "project", "projectId": p1 },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Manual Only",
            "enabled": true,
            "trigger": { "type": "manual" },
            "action": { "type": "start_session", "prompt": "Manual" },
            "target": { "type": "project", "projectId": p1 },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (head_st, head_bytes) =
        send_raw(h.port(), TOKEN, "HEAD", "/api/automations/upcoming", None).await;
    assert_eq!(head_st, StatusCode::OK);
    assert!(head_bytes.is_empty());

    let (st, settings_off) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/settings",
        Some(&json!({ "automations": { "enabled": false } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{settings_off}");

    let (st, off_body) = req_json(h.port(), TOKEN, "GET", "/api/automations/upcoming", None).await;
    assert_eq!(st, StatusCode::OK, "{off_body}");
    assert_eq!(
        off_body.as_array().map(Vec::len),
        Some(0),
        "global switch off must return empty upcoming runs"
    );

    let (st, settings_resp) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/settings",
        Some(&json!({ "automations": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{settings_resp}");

    let (st, all_upcoming) =
        req_json(h.port(), TOKEN, "GET", "/api/automations/upcoming", None).await;
    assert_eq!(st, StatusCode::OK, "{all_upcoming}");
    let items = all_upcoming.as_array().expect("upcoming array");
    assert_eq!(
        items.len(),
        2,
        "only 2 enabled cron automations: {all_upcoming}"
    );
    let first = items[0]["at"].as_str().expect("first time");
    let second = items[1]["at"].as_str().expect("second time");
    assert!(first.ends_with('Z') && second.ends_with('Z'));
    assert!(first <= second);
    let fast_index = usize::from(first == second && fast_id > hourly_id);
    let fast = &items[fast_index];
    assert_eq!(fast["automationId"], fast_id);
    assert_eq!(fast["projectId"], p1);
    assert_eq!(fast["name"], "Fast Sweep");
    assert_eq!(fast["workKey"], "automation:fast-sweep");
    assert_eq!(fast["skipped"], false);
    assert_eq!(items[1 - fast_index]["automationId"], hourly_id);

    let (st, limited) = req_json(
        h.port(),
        TOKEN,
        "GET",
        "/api/automations/upcoming?limit=1",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(limited.as_array().map(Vec::len), Some(1));

    let (st, filtered) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/upcoming?projectId={p2}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let f_arr = filtered.as_array().expect("filtered array");
    assert_eq!(f_arr.len(), 1);
    assert_eq!(f_arr[0]["automationId"], hourly_id);
    assert_eq!(f_arr[0]["projectId"], p2);

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{fast_id}/skip-next"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, after_skip) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/upcoming?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let skipped_rows = after_skip.as_array().expect("skipped array");
    assert_eq!(skipped_rows.len(), 2, "{after_skip}");
    assert_eq!(skipped_rows[0]["skipped"], true);
    assert_eq!(skipped_rows[1]["skipped"], false);
    assert!(skipped_rows[0]["at"].as_str() < skipped_rows[1]["at"].as_str());

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{fast_id}/unskip-next"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, after_unskip) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/upcoming?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let unskipped = after_unskip.as_array().expect("unskipped array");
    assert_eq!(unskipped.len(), 1);
    assert_eq!(unskipped[0]["skipped"], false);

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{fast_id}/pause"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, paused_list) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/upcoming?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(paused_list.as_array().map(Vec::len), Some(0));

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{fast_id}/resume"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        &format!("/api/projects/{p1}/automations/settings"),
        Some(&json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, proj_off_list) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/upcoming?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(proj_off_list.as_array().map(Vec::len), Some(0));

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        &format!("/api/projects/{p1}/automations/settings"),
        Some(&json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, restored) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/upcoming?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(restored.as_array().map(Vec::len), Some(1));

    h.shutdown().await;
}

#[tokio::test]
async fn t4_automations_project_scoping_raw_compat_and_skip_next_contract() {
    let h = Harness::start("proj-scope-contract").await;

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/settings",
        Some(&json!({ "automations": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let p1 = create_project(&h, "scope-p1", "local").await;
    let p2 = create_project(&h, "scope-p2", "local").await;

    let (st, p1_created) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "templateId": "refactor-sweep",
            "projectId": p1,
            "enabled": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{p1_created}");
    let p1_auto_id = p1_created["id"].as_str().expect("p1 id").to_string();

    let (st, p2_created) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "templateId": "security-audit",
            "projectId": p2,
            "enabled": true,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{p2_created}");
    let p2_auto_id = p2_created["id"].as_str().expect("p2 id").to_string();

    let (st, all_created) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "All Projects Sweep",
            "enabled": false,
            "trigger": { "type": "manual" },
            "action": { "type": "start_session", "prompt": "Check all" },
            "target": { "type": "all_projects" },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{all_created}");
    let all_auto_id = all_created["id"].as_str().expect("all id").to_string();

    let (st, bot_created) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "Bot Scoped Only",
            "enabled": true,
            "trigger": { "type": "manual" },
            "action": { "type": "start_session", "prompt": "Bot job" },
            "target": { "botId": "bot-alpha" },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");
    let bot_auto_id = bot_created["id"].as_str().expect("bot id").to_string();

    let (st, raw_all) = req_json(h.port(), TOKEN, "GET", "/api/automations", None).await;
    assert_eq!(st, StatusCode::OK, "{raw_all}");
    assert_eq!(raw_all.as_array().map(Vec::len), Some(4));

    let (st, raw_bot) = req_json(
        h.port(),
        TOKEN,
        "GET",
        "/api/automations?botId=bot-alpha",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{raw_bot}");
    let bot_arr = raw_bot.as_array().expect("raw bot array");
    assert_eq!(bot_arr.len(), 1);
    assert_eq!(bot_arr[0]["id"], bot_auto_id);

    let (st, p1_list) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p1_list}");
    assert_eq!(p1_list["errors"], json!([]));
    let p1_items = p1_list["automations"].as_array().expect("p1 automations");
    let p1_ids: Vec<&str> = p1_items
        .iter()
        .filter_map(|i| i["automation"]["id"].as_str())
        .collect();
    assert!(p1_ids.contains(&p1_auto_id.as_str()), "{p1_list}");
    assert!(p1_ids.contains(&all_auto_id.as_str()), "{p1_list}");
    assert!(
        !p1_ids.contains(&p2_auto_id.as_str()),
        "p2 leaked into p1: {p1_list}"
    );
    assert!(
        !p1_ids.contains(&bot_auto_id.as_str()),
        "bot leaked into p1: {p1_list}"
    );

    let (st, p2_list) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations?projectId={p2}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p2_list}");
    let p2_ids: Vec<&str> = p2_list["automations"]
        .as_array()
        .expect("p2 automations")
        .iter()
        .filter_map(|i| i["automation"]["id"].as_str())
        .collect();
    assert!(p2_ids.contains(&p2_auto_id.as_str()), "{p2_list}");
    assert!(p2_ids.contains(&all_auto_id.as_str()), "{p2_list}");
    assert!(
        !p2_ids.contains(&p1_auto_id.as_str()),
        "p1 leaked into p2: {p2_list}"
    );
    assert!(
        !p2_ids.contains(&bot_auto_id.as_str()),
        "bot leaked into p2: {p2_list}"
    );

    let (st, web_all) =
        req_json(h.port(), TOKEN, "GET", "/api/automations?format=list", None).await;
    assert_eq!(st, StatusCode::OK, "{web_all}");
    assert_eq!(web_all["errors"], json!([]));
    assert_eq!(web_all["automations"].as_array().map(Vec::len), Some(4));

    let (st, patched) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        &format!("/api/automations/{p1_auto_id}"),
        Some(&json!({ "name": "Refactor sweep renamed" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    assert_eq!(patched["name"], "Refactor sweep renamed");

    let (st, skip_resp) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/skip-next"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skip_resp}");
    assert_eq!(skip_resp["ok"], true);
    assert_eq!(skip_resp["skipped"]["automationId"], p1_auto_id);
    assert_eq!(skip_resp["skipped"]["projectId"], p1);
    assert_eq!(skip_resp["skipped"]["skipped"], true);

    let (st, unskip_resp) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/unskip-next"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{unskip_resp}");
    assert_eq!(unskip_resp["ok"], true);
    assert_eq!(unskip_resp["next"]["automationId"], p1_auto_id);
    assert_eq!(unskip_resp["next"]["skipped"], false);

    let (st, p1_run) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/run"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p1_run}");
    assert!(
        matches!(p1_run["status"].as_str(), Some("started" | "queued")),
        "{p1_run}"
    );

    let (st, p1_runs) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/runs?projectId={p1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p1_runs}");
    let p1_run_arr = p1_runs.as_array().expect("p1 runs array");
    assert_eq!(p1_run_arr.len(), 1);
    assert_eq!(p1_run_arr[0]["automationId"], p1_auto_id);

    let (st, p2_runs) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/runs?projectId={p2}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p2_runs}");
    assert_eq!(p2_runs.as_array().map(Vec::len), Some(0));

    let (st, p1_item) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/{p1_auto_id}?format=list"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p1_item}");
    assert_eq!(p1_item["automation"]["id"], p1_auto_id);
    assert_eq!(p1_item["readOnly"], false);
    assert_eq!(p1_item["states"][0]["paused"], false);
    assert_eq!(p1_item["states"][0]["enabled"], true);
    let initial_next = p1_item["states"][0]["nextRunAt"]
        .as_str()
        .expect("real nextRunAt on cron automation")
        .to_string();
    assert!(p1_item["states"][0]["skipNextAt"].is_null());

    let (st, all_item) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/{all_auto_id}?format=list"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{all_item}");
    assert!(all_item["automation"]["guards"]["maxPerDay"].is_null());
    assert_eq!(all_item["readOnly"], false);

    let (st, skip_global) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/skip-next"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{skip_global}");
    assert_eq!(skip_global["skipped"]["skipped"], true);

    let (st, after_skip_item) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/{p1_auto_id}?format=list"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_skip_item}");
    assert_eq!(after_skip_item["states"][0]["nextRunAt"], initial_next);
    assert_eq!(after_skip_item["states"][0]["skipNextAt"], initial_next);

    let (st, unskip_scoped) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/unskip-next"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{unskip_scoped}");
    assert_eq!(unskip_scoped["next"]["skipped"], false);

    let (st, after_unskip_item) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations/{p1_auto_id}?format=list"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_unskip_item}");
    assert!(after_unskip_item["states"][0]["skipNextAt"].is_null());

    let (st, paused_item) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/pause"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{paused_item}");
    assert_eq!(paused_item["states"][0]["paused"], true);
    assert_eq!(paused_item["states"][0]["enabled"], false);
    assert!(paused_item["states"][0]["nextRunAt"].is_null());

    let (st, resumed_item) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/resume"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resumed_item}");
    assert_eq!(resumed_item["states"][0]["paused"], false);
    assert_eq!(resumed_item["states"][0]["enabled"], true);
    assert!(resumed_item["states"][0]["nextRunAt"].is_string());

    let (st, all_enabled_p1) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{all_auto_id}/enable?format=list"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{all_enabled_p1}");
    assert_eq!(all_enabled_p1["states"][0]["projectId"], p1);
    assert_eq!(all_enabled_p1["states"][0]["enabledOverride"], true);
    assert_eq!(all_enabled_p1["states"][0]["enabled"], true);

    let (st, all_cleared) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{all_auto_id}/clear-override"),
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{all_cleared}");
    assert!(all_cleared["states"][0]["enabledOverride"].is_null());
    assert_eq!(all_cleared["states"][0]["enabled"], false);

    let (st, disabled_p1) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/disable?format=list"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{disabled_p1}");
    assert_eq!(disabled_p1["automation"]["enabled"], false);
    assert_eq!(disabled_p1["states"][0]["enabled"], false);

    let (st, dup_item) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{p1_auto_id}/duplicate?format=list"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{dup_item}");
    assert_eq!(dup_item["automation"]["enabled"], false);
    assert_eq!(dup_item["readOnly"], false);

    let (st, unknown_skip) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations/does-not-exist/skip-next",
        Some(&json!({ "projectId": p1 })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unknown_skip}");

    let stream = TcpStream::connect(("127.0.0.1", h.port()))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bad_req = Request::builder()
        .method("POST")
        .uri(format!("/api/automations/{p1_auto_id}/skip-next"))
        .header("host", format!("127.0.0.1:{}", h.port()))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from_static(b"{not-valid-json")))
        .expect("build bad request");
    let bad_resp = sender
        .send_request(bad_req)
        .await
        .expect("send bad request");
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

    let (st, snap_after_runs) = req_json(h.port(), TOKEN, "GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap_after_runs}");
    let scheduled = snap_after_runs["scheduled"]
        .as_array()
        .expect("snapshot.scheduled array");
    assert!(
        !scheduled.is_empty(),
        "enabled cron automation must appear in snapshot.scheduled: {snap_after_runs}"
    );
    for entry in scheduled {
        assert!(
            entry["automationId"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "scheduled entry must carry automationId: {entry}"
        );
        assert!(
            entry["name"].as_str().is_some_and(|s| !s.is_empty()),
            "scheduled entry must carry ScheduledRun.name (not AutomationRunRecord): {entry}"
        );
        assert!(
            entry["at"].as_str().is_some_and(|s| !s.is_empty()),
            "scheduled entry must carry ScheduledRun.at (not AutomationRunRecord): {entry}"
        );
        assert!(
            entry["skipped"].is_boolean(),
            "scheduled entry must carry boolean skipped: {entry}"
        );
    }

    h.shutdown().await;
}

#[tokio::test]
async fn t5_project_overrides_cron_event_pause_skip_restart_and_compat() {
    let h = Harness::start("t5-override-dispatch").await;
    let pa = create_project(&h, "ProjA", "local").await;
    let pb = create_project(&h, "ProjB", "local").await;

    let (st, cron_on) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "AllProj Cron Default On",
            "enabled": true,
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Cron default on" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{cron_on}");
    let cron_on_id = cron_on["id"].as_str().expect("cron_on id").to_string();

    let (st, cron_off) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "AllProj Cron Default Off",
            "enabled": false,
            "trigger": { "type": "cron", "expression": "* * * * *" },
            "action": { "type": "start_session", "prompt": "Cron default off" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{cron_off}");
    let cron_off_id = cron_off["id"].as_str().expect("cron_off id").to_string();

    let (st, ev_on) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "AllProj Event Default On",
            "enabled": true,
            "trigger": { "type": "event", "event": "ci.completed" },
            "action": { "type": "start_session", "prompt": "Event default on" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ev_on}");
    let ev_on_id = ev_on["id"].as_str().expect("ev_on id").to_string();

    let (st, ev_off) = req_json(
        h.port(),
        TOKEN,
        "POST",
        "/api/automations",
        Some(&json!({
            "name": "AllProj Event Default Off",
            "enabled": false,
            "trigger": { "type": "event", "event": "ci.completed" },
            "action": { "type": "start_session", "prompt": "Event default off" },
            "target": { "type": "all_projects" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ev_off}");
    let ev_off_id = ev_off["id"].as_str().expect("ev_off id").to_string();

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/disable"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_off_id}/enable"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{ev_on_id}/disable"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{ev_off_id}/enable"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, list_a) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations?projectId={pa}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_a}");
    let find_enabled = |body: &Value, id: &str| -> bool {
        body["automations"]
            .as_array()
            .expect("automations array")
            .iter()
            .find(|item| item["automation"]["id"].as_str() == Some(id))
            .and_then(|item| {
                item["states"]
                    .as_array()?
                    .first()?
                    .get("enabled")?
                    .as_bool()
            })
            .expect("state enabled")
    };
    assert!(!find_enabled(&list_a, &cron_on_id));
    assert!(find_enabled(&list_a, &cron_off_id));
    assert!(!find_enabled(&list_a, &ev_on_id));
    assert!(find_enabled(&list_a, &ev_off_id));

    let (st, list_b) = req_json(
        h.port(),
        TOKEN,
        "GET",
        &format!("/api/automations?projectId={pb}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list_b}");
    assert!(find_enabled(&list_b, &cron_on_id));
    assert!(!find_enabled(&list_b, &cron_off_id));
    assert!(find_enabled(&list_b, &ev_on_id));
    assert!(!find_enabled(&list_b, &ev_off_id));

    let srv_state = h.server.state();
    let db = Arc::clone(srv_state.db.as_ref().expect("db"));
    let runtime = AutomationRuntime {
        db: Arc::clone(&db),
        state: Arc::clone(&srv_state.batch3_state.session),
        realtime: Arc::clone(&srv_state.batch4_state),
        data_dir: h.data_dir.clone(),
    };
    let power_gate = PowerGate::from_provider(FakePowerStateProvider::new(false, true, 1));
    let base_ms: i64 = 1_766_000_000_000;
    let mut sched = AutomationSchedulerState::new(base_ms);

    let tick1 =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut sched, base_ms + 60_000).await;
    assert_eq!(
        tick1.len(),
        2,
        "expected exactly 1 run for cron_on(B) and 1 run for cron_off(A): {tick1:?}"
    );
    let run_on_b = tick1
        .iter()
        .find(|r| r.automation_id == cron_on_id)
        .expect("cron_on must run on B");
    assert_eq!(run_on_b.project_id.as_deref(), Some(pb.as_str()));
    let sess_on_b = run_on_b.session_id.as_deref().expect("cron_on session");
    assert_eq!(
        db.get_session(sess_on_b)
            .expect("sess b")
            .project_id
            .as_deref(),
        Some(pb.as_str())
    );
    let run_off_a = tick1
        .iter()
        .find(|r| r.automation_id == cron_off_id)
        .expect("cron_off must run on A");
    assert_eq!(run_off_a.project_id.as_deref(), Some(pa.as_str()));
    let sess_off_a = run_off_a.session_id.as_deref().expect("cron_off session");
    assert_eq!(
        db.get_session(sess_off_a)
            .expect("sess a")
            .project_id
            .as_deref(),
        Some(pa.as_str())
    );
    db.update_automation_run_state(&run_on_b.id, "completed", None, None, true)
        .expect("complete run_on_b");
    db.update_automation_run_state(&run_off_a.id, "completed", None, None, true)
        .expect("complete run_off_a");

    let mut restarted = AutomationSchedulerState::new(base_ms);
    let tick1_dup =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut restarted, base_ms + 60_000)
            .await;
    assert!(
        tick1_dup.is_empty(),
        "restarted scheduler must not double-fire same slot: {tick1_dup:?}"
    );

    let ev_runs_a =
        dispatch_automation_event(&runtime, "ci.completed", Some(&pa), &json!({ "ok": true }))
            .await;
    assert_eq!(
        ev_runs_a.len(),
        1,
        "only ev_off enabled on A: {ev_runs_a:?}"
    );
    assert_eq!(ev_runs_a[0].automation_id, ev_off_id);
    assert_eq!(ev_runs_a[0].project_id.as_deref(), Some(pa.as_str()));
    assert_eq!(
        db.get_session(ev_runs_a[0].session_id.as_deref().expect("ev a sess"))
            .expect("get ev a sess")
            .project_id
            .as_deref(),
        Some(pa.as_str())
    );

    let ev_runs_b =
        dispatch_automation_event(&runtime, "ci.completed", Some(&pb), &json!({ "ok": true }))
            .await;
    assert_eq!(ev_runs_b.len(), 1, "only ev_on enabled on B: {ev_runs_b:?}");
    assert_eq!(ev_runs_b[0].automation_id, ev_on_id);
    assert_eq!(ev_runs_b[0].project_id.as_deref(), Some(pb.as_str()));
    assert_eq!(
        db.get_session(ev_runs_b[0].session_id.as_deref().expect("ev b sess"))
            .expect("get ev b sess")
            .project_id
            .as_deref(),
        Some(pb.as_str())
    );

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/clear-override"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/skip-next"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let tick2 =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut sched, base_ms + 120_000).await;
    let cron_on_t2: Vec<_> = tick2
        .iter()
        .filter(|r| r.automation_id == cron_on_id)
        .collect();
    assert_eq!(
        cron_on_t2.len(),
        2,
        "cron_on must isolate skip_next on A from execution on B: {cron_on_t2:?}"
    );
    let skip_a = cron_on_t2
        .iter()
        .find(|r| r.project_id.as_deref() == Some(pa.as_str()))
        .expect("A skipped run");
    assert_eq!(skip_a.status, "skipped");
    assert_eq!(skip_a.skip_reason.as_deref(), Some("skip_next"));
    assert!(skip_a.session_id.is_none());
    let exec_b = cron_on_t2
        .iter()
        .find(|r| r.project_id.as_deref() == Some(pb.as_str()))
        .expect("B executed run");
    assert_ne!(exec_b.status, "skipped");
    assert!(exec_b.session_id.is_some());
    db.update_automation_run_state(&exec_b.id, "completed", None, None, true)
        .expect("complete exec_b");

    let mut restarted_t2 = AutomationSchedulerState::new(base_ms + 60_000);
    let tick2_dup =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut restarted_t2, base_ms + 120_000)
            .await;
    assert!(
        tick2_dup.is_empty(),
        "recreated scheduler state must not re-fire skipped or executed per-project slots: {tick2_dup:?}"
    );

    let reopened_db = Arc::new(
        af_desk_db::DeskDb::open(db.db_path().expect("db path"), None).expect("reopen db"),
    );
    let reopened_runtime = AutomationRuntime {
        db: Arc::clone(&reopened_db),
        state: Arc::clone(&srv_state.batch3_state.session),
        realtime: Arc::clone(&srv_state.batch4_state),
        data_dir: h.data_dir.clone(),
    };
    let mut reopened_sched = AutomationSchedulerState::new(base_ms + 60_000);
    let tick2_reopened = run_automation_scheduler_tick(
        &reopened_runtime,
        &power_gate,
        &mut reopened_sched,
        base_ms + 120_000,
    )
    .await;
    assert!(
        tick2_reopened.is_empty(),
        "reopened DeskDb process restart must not re-fire skipped or executed per-project slots: {tick2_reopened:?}"
    );

    let legacy_slot_ms = base_ms + 180_000;
    let legacy_key = format!("cron:{cron_on_id}:{}", legacy_slot_ms / 60_000);
    db.create_automation_run_with_details(AutomationRunSpec {
        automation_id: &cron_on_id,
        project_id: Some(&pa),
        triggered_by: "cron",
        status: "completed",
        session_id: None,
        skip_reason: None,
        work_key_override: Some(&legacy_key),
    })
    .expect("seed legacy key for A");
    let tick3 =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut sched, legacy_slot_ms).await;
    let cron_on_t3: Vec<_> = tick3
        .iter()
        .filter(|r| r.automation_id == cron_on_id)
        .collect();
    assert_eq!(
        cron_on_t3.len(),
        1,
        "legacy single key on A must dedup A without blocking B: {cron_on_t3:?}"
    );
    assert_eq!(cron_on_t3[0].project_id.as_deref(), Some(pb.as_str()));
    db.update_automation_run_state(&cron_on_t3[0].id, "completed", None, None, true)
        .expect("complete cron_on_t3");

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/pause"),
        Some(&json!({ "projectId": pb })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{ev_on_id}/pause"),
        Some(&json!({ "projectId": pb })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tick4 =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut sched, base_ms + 240_000).await;
    let cron_on_t4: Vec<_> = tick4
        .iter()
        .filter(|r| r.automation_id == cron_on_id)
        .collect();
    assert_eq!(cron_on_t4.len(), 1);
    assert_eq!(cron_on_t4[0].project_id.as_deref(), Some(pa.as_str()));
    db.update_automation_run_state(&cron_on_t4[0].id, "completed", None, None, true)
        .expect("complete cron_on_t4");
    let ev_b_paused =
        dispatch_automation_event(&runtime, "ci.completed", Some(&pb), &json!({ "ok": true }))
            .await;
    assert!(
        ev_b_paused.is_empty(),
        "paused project B must block event dispatch"
    );

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/settings",
        Some(&json!({ "automations": { "enabled": false } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tick5 =
        run_automation_scheduler_tick(&runtime, &power_gate, &mut sched, base_ms + 300_000).await;
    assert!(
        tick5.is_empty(),
        "global pause must block all cron ticks: {tick5:?}"
    );
    let ev_a_global_paused =
        dispatch_automation_event(&runtime, "ci.completed", Some(&pa), &json!({ "ok": true }))
            .await;
    assert!(
        ev_a_global_paused.is_empty(),
        "global pause must block all event dispatches: {ev_a_global_paused:?}"
    );
    let (st, manual_paused) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/run"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "global pause must still block manual run: {manual_paused}"
    );

    let (st, _) = req_json(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/settings",
        Some(&json!({ "automations": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, manual_ok) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/run"),
        Some(&json!({ "projectId": pa })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "manual run must work after global unpause: {manual_ok}"
    );
    assert_eq!(manual_ok["status"].as_str(), Some("started"));

    let (st, dup_resp) = req_json(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/automations/{cron_on_id}/duplicate?format=list"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{dup_resp}");
    assert_eq!(dup_resp["automation"]["enabled"].as_bool(), Some(false));

    h.shutdown().await;
}
