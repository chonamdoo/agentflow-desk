use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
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
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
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
        Some(&json!({ "enable": false })),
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
    assert_eq!(
        local_tids,
        vec!["security-audit", "dependency-updates", "test-coverage"]
    );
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
            "test-coverage",
            "issue-triage",
            "stale-pr-follow-up",
        ]
    );
    assert!(gh_items.iter().all(|a| a["enabled"] == true));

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
