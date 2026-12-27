#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::{SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, SCOPE_QA_NODE};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_factory_core::{IssueRef, ItemState, SpecApprovalRecord, SpecApprovalState, StageData};
use chrono::{Duration, SecondsFormat, Utc};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "starter-issues-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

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
            "af-starter-issues-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");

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
            version: "0.0.0-starter-issues".to_string(),
            instance_id: "starter-issues-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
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

    fn open_db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), None).expect("open db")
    }

    async fn pair_token(&self, scope: &str) -> (String, String) {
        let mut issue_payload = json!({
            "allowLoopback": true,
            "scope": scope,
        });
        if scope == SCOPE_QA_NODE {
            issue_payload["nodeId"] = json!("qa-node-starter-test");
        }
        let (issue_status, _, issued) = request_with_body(
            self.port(),
            Some(TOKEN),
            "POST",
            "/api/network/mobile-pair",
            Some(&issue_payload),
        )
        .await;
        assert_eq!(issue_status, StatusCode::OK, "issue pair code: {issued}");
        let code = issued["code"].as_str().expect("pair code");
        let env_id = issued["environmentId"].as_str().expect("env id");
        let mut exchange_payload = json!({
            "code": code,
            "deviceName": format!("device-{scope}"),
            "platform": "ios",
            "scope": scope,
            "env": env_id,
        });
        if scope == SCOPE_QA_NODE {
            exchange_payload["nodeId"] = json!("qa-node-starter-test");
        }
        let (ex_status, _, exchanged) = request_with_body(
            self.port(),
            None,
            "POST",
            "/api/auth/pair/exchange",
            Some(&exchange_payload),
        )
        .await;
        assert_eq!(ex_status, StatusCode::OK, "exchange pair code: {exchanged}");
        (
            exchanged["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string(),
            exchanged["sessionToken"]
                .as_str()
                .expect("sessionToken")
                .to_string(),
        )
    }

    async fn revoke_device(&self, session_id: &str) {
        let (status, _, body) = request_full(
            self.port(),
            Some(TOKEN),
            "DELETE",
            &format!("/api/network/devices/{session_id}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "revoke device: {body}");
        assert_eq!(body["revoked"], json!(true), "{body}");
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn request_full(
    port: u16,
    token: Option<&str>,
    method: &str,
    path: &str,
) -> (StatusCode, Option<String>, Value) {
    request_with_body(port, token, method, path, None).await
}

async fn request_with_body(
    port: u16,
    token: Option<&str>,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, Option<String>, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let method = Method::from_bytes(method.as_bytes()).expect("method");
    let payload = if let Some(val) = json_body {
        serde_json::to_vec(val).expect("encode json body")
    } else if method == Method::GET || method == Method::HEAD || method == Method::DELETE {
        Vec::new()
    } else {
        b"{}".to_vec()
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let cache_control = resp
        .headers()
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (
        status,
        cache_control,
        serde_json::from_slice(&raw).unwrap_or(Value::Null),
    )
}

fn rfc3339_offset(seconds_ago: i64) -> String {
    (Utc::now() - Duration::seconds(seconds_ago)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn af_call_lines(data_dir: &Path) -> usize {
    fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .map(|s| s.lines().filter(|l| !l.is_empty()).count())
        .unwrap_or(0)
}

fn db_row_total(data_dir: &Path) -> i64 {
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        let mut total = 0i64;
        for table in tables {
            let count: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })?;
            total += count;
        }
        Ok(total)
    })
    .expect("count rows")
}

fn seed_project_with_path(
    db: &DeskDb,
    id: &str,
    path: &Path,
    github: Option<Value>,
    archived_at: Option<&str>,
) {
    let now = rfc3339_offset(120);
    let gh_str = github.map(|v| serde_json::to_string(&v).expect("github json"));
    let path_str = path.to_string_lossy().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, autonomy_mode, vision_path, kill_switch, pinned, sort_order, github, created_at, updated_at, archived_at)
             VALUES (?1, 'github', ?2, ?2, ?3, 1, 'assisted', 'VISION.md', 0, 0, 0, ?4, ?5, ?5, ?6)",
            params![id, id, path_str, gh_str, now, archived_at],
        )?;
        Ok(())
    })
    .expect("seed project");
}

fn seed_sync(db: &DeskDb, project_id: &str, last_sync_at: Option<&str>, last_error: Option<&str>) {
    let now = rfc3339_offset(10);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO github_sync_state (project_id, last_sync_at, last_error, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![project_id, last_sync_at, last_error, now],
        )?;
        Ok(())
    })
    .expect("seed sync");
}

struct IssueSeed<'a> {
    project_id: &'a str,
    number: i64,
    title: &'a str,
    state: &'a str,
    url: &'a str,
    body: &'a str,
    synced_at: &'a str,
}

fn seed_issue(db: &DeskDb, seed: IssueSeed<'_>) {
    let IssueSeed {
        project_id,
        number,
        title,
        state,
        url,
        body,
        synced_at,
    } = seed;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO github_issues (project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5, '[\"bug\"]', 'author', ?6, 5, ?7, ?7, NULL, NULL, ?7)",
            params![project_id, number, title, state, url, body, synced_at],
        )?;
        Ok(())
    })
    .expect("seed issue");
}

struct SessionSeed<'a> {
    id: &'a str,
    project_id: &'a str,
    title: Option<&'a str>,
    status: &'a str,
    issue: Option<Value>,
    updated_at: &'a str,
    archived_at: Option<&'a str>,
}

fn seed_session(db: &DeskDb, seed: SessionSeed<'_>) {
    let SessionSeed {
        id,
        project_id,
        title,
        status,
        issue,
        updated_at,
        archived_at,
    } = seed;
    let issue_str = issue.map(|v| serde_json::to_string(&v).expect("issue json"));
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, plan_mode, status, cwd, issue, created_at, updated_at, archived_at)
             VALUES (?1, ?2, 'coding', '{\"kind\":\"human\"}', 'work', 'work', '{}', ?3, 'claude', 'supervised', 0, ?4, '/tmp/demo', ?5, ?6, ?6, ?7)",
            params![id, project_id, title, status, issue_str, updated_at, archived_at],
        )?;
        Ok(())
    })
    .expect("seed session");
}

fn seed_inbox(
    db: &DeskDb,
    id: &str,
    kind: &str,
    project_id: &str,
    session_id: Option<&str>,
    updated_at: &str,
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, attempts, created_at, updated_at)
             VALUES (?1, ?2, 'open', 'normal', 'normal', 'need approval', ?3, ?4, 0, ?5, ?5)",
            params![id, kind, project_id, session_id, updated_at],
        )?;
        Ok(())
    })
    .expect("seed inbox");
}

fn seed_factory_item(
    db: &DeskDb,
    id: &str,
    project_id: &str,
    work_key: &str,
    state: &ItemState,
    updated_at: &str,
) {
    let item_json = serde_json::to_string(state).expect("item json");
    let stage = state.stage().as_str().to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)",
            params![id, project_id, stage, work_key, item_json, updated_at],
        )?;
        Ok(())
    })
    .expect("seed factory item");
}

#[tokio::test]
async fn starter_issues_e2e_minimal_response_filtering_ranking_and_zero_side_effects() {
    let h = Harness::start("minimal").await;
    let db = h.open_db();
    let repo_dir = h.root.join("repo-p1");
    fs::create_dir_all(repo_dir.join(".git")).expect("git dir");
    fs::write(
        repo_dir.join(".git/config"),
        "[remote \"origin\"]\n\turl = https://github.com/example-org/demo-app.git\n",
    )
    .expect("git config");

    let synced_at = rfc3339_offset(60);
    let stale_item_at = rfc3339_offset(180);
    seed_project_with_path(
        &db,
        "proj-1",
        &repo_dir,
        Some(json!({ "owner": "example-org", "repo": "demo-app" })),
        None,
    );
    seed_sync(&db, "proj-1", Some(&synced_at), None);

    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 42,
            title: "\u{202E}<script>alert(1)</script>\n\t/deploy rm -rf",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/42",
            body: "TOP_SECRET_ISSUE_BODY_42",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 43,
            title: "Failed work issue",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/43",
            body: "TOP_SECRET_ISSUE_BODY_43",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 44,
            title: "Verified factory work item issue",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/44",
            body: "TOP_SECRET_ISSUE_BODY_44",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 45,
            title: "Unlinked open issue",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/45",
            body: "TOP_SECRET_ISSUE_BODY_45",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 46,
            title: "Closed linked issue",
            state: "closed",
            url: "https://github.com/example-org/demo-app/issues/46",
            body: "TOP_SECRET_ISSUE_BODY_46",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 47,
            title: "Missing from latest sync",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/47",
            body: "TOP_SECRET_ISSUE_BODY_47",
            synced_at: &stale_item_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 48,
            title: "Other repo collision",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/48",
            body: "TOP_SECRET_ISSUE_BODY_48",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-1",
            number: 49,
            title: "Archived session only",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/49",
            body: "TOP_SECRET_ISSUE_BODY_49",
            synced_at: &synced_at,
        },
    );

    seed_session(
        &db,
        SessionSeed {
            id: "sess-42-a",
            project_id: "proj-1",
            title: Some("Old session 42"),
            status: "idle",
            issue: Some(
                json!({ "number": 42, "url": "https://github.com/example-org/demo-app/issues/42" }),
            ),
            updated_at: &rfc3339_offset(50),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-42-b",
            project_id: "proj-1",
            title: Some("New session 42"),
            status: "idle",
            issue: Some(
                json!({ "number": 42, "url": "https://github.com/example-org/demo-app/issues/42" }),
            ),
            updated_at: &rfc3339_offset(20),
            archived_at: None,
        },
    );
    seed_inbox(
        &db,
        "inb-42",
        "approval",
        "proj-1",
        Some("sess-42-a"),
        &rfc3339_offset(15),
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-43",
            project_id: "proj-1",
            title: Some("Failed session 43"),
            status: "failed",
            issue: Some(
                json!({ "number": 43, "url": "https://github.com/example-org/demo-app/issues/43" }),
            ),
            updated_at: &rfc3339_offset(30),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-46-closed",
            project_id: "proj-1",
            title: Some("Closed issue session"),
            status: "idle",
            issue: Some(
                json!({ "number": 46, "url": "https://github.com/example-org/demo-app/issues/46" }),
            ),
            updated_at: &rfc3339_offset(25),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-47-stale",
            project_id: "proj-1",
            title: Some("Stale issue session"),
            status: "idle",
            issue: Some(
                json!({ "number": 47, "url": "https://github.com/example-org/demo-app/issues/47" }),
            ),
            updated_at: &rfc3339_offset(25),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-48-other-repo",
            project_id: "proj-1",
            title: Some("Wrong repo link"),
            status: "idle",
            issue: Some(
                json!({ "number": 48, "url": "https://github.com/other-org/other-app/issues/48" }),
            ),
            updated_at: &rfc3339_offset(10),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-48-invalid",
            project_id: "proj-1",
            title: Some("Invalid fallback URL"),
            status: "idle",
            issue: Some(json!({ "number": 48, "url": "https://issue.invalid/proj-1/issues/48" })),
            updated_at: &rfc3339_offset(10),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-49-archived",
            project_id: "proj-1",
            title: Some("Archived session"),
            status: "idle",
            issue: Some(
                json!({ "number": 49, "url": "https://github.com/example-org/demo-app/issues/49" }),
            ),
            updated_at: &rfc3339_offset(10),
            archived_at: Some(&rfc3339_offset(5)),
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-45-title-only",
            project_id: "proj-1",
            title: Some("Investigate #45"),
            status: "idle",
            issue: None,
            updated_at: &rfc3339_offset(10),
            archived_at: None,
        },
    );

    let fi_44 = ItemState {
        id: "fi-44".to_string(),
        issue: IssueRef {
            repo: "example-org/demo-app".to_string(),
            number: 44,
            title: "Verified factory work item issue".to_string(),
            author: "dev".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
        work_type: None,
        trust: None,
        last_request_id: None,
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        provider: None,
        spec_approval: Some(SpecApprovalRecord {
            state: SpecApprovalState::Approved,
            requested_at: None,
            decided_at: None,
            by: None,
            feedback: None,
            rounds: 1,
            sent_at: None,
        }),
        post_merge: None,
        data: StageData::Queued {
            request_id: "req-44".to_string(),
            resume_required: false,
        },
    };
    seed_factory_item(
        &db,
        "fi-44",
        "proj-1",
        "issue:example-org/demo-app#44",
        &fi_44,
        &rfc3339_offset(40),
    );

    let (snap_status, _, snap_body) =
        request_full(h.port(), Some(TOKEN), "GET", "/api/snapshot").await;
    assert_eq!(snap_status, StatusCode::OK);
    assert_eq!(
        snap_body["capabilities"]["items"]["sessions.starter_issues"],
        json!({ "state": "available" })
    );

    let rows_before = db_row_total(&h.data_dir);
    let af_before = af_call_lines(&h.data_dir);

    let (status, cache_control, body) = request_full(
        h.port(),
        Some(TOKEN),
        "GET",
        "/api/projects/proj-1/starter-issues?limit=50",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(cache_control.as_deref(), Some("no-store"));
    assert_eq!(body["status"], json!("ok"));
    assert_eq!(body["repo"], json!("example-org/demo-app"));
    assert_eq!(body["staleAfterSec"], json!(900));

    let items = body["items"].as_array().expect("items array");
    assert_eq!(items.len(), 3, "{body}");
    assert_eq!(items[0]["number"], json!(42));
    assert_eq!(items[0]["reasonKind"], json!("needs_confirmation"));
    assert_eq!(items[0]["linkedSessionCount"], json!(2));
    assert_eq!(
        items[0]["title"],
        json!("<script>alert(1)</script> /deploy rm -rf")
    );
    assert_eq!(items[0]["state"], json!("open"));

    assert_eq!(items[1]["number"], json!(43));
    assert_eq!(items[1]["reasonKind"], json!("failed_work"));

    assert_eq!(items[2]["number"], json!(44));
    assert_eq!(items[2]["reasonKind"], json!("linked_open"));
    assert_eq!(items[2]["linkSource"], json!("work_item"));

    let raw_json = serde_json::to_string(&body).expect("json");
    assert!(!raw_json.contains("TOP_SECRET_ISSUE_BODY"));
    assert!(!raw_json.contains("\"body\""));
    assert!(!raw_json.contains("\"comments\""));
    assert!(!raw_json.contains("\"recentComments\""));

    let (bad_limit_status, _, _) = request_full(
        h.port(),
        Some(TOKEN),
        "GET",
        "/api/projects/proj-1/starter-issues?limit=0",
    )
    .await;
    assert_eq!(bad_limit_status, StatusCode::BAD_REQUEST);

    let (post_status, _, post_body) = request_full(
        h.port(),
        Some(TOKEN),
        "POST",
        "/api/projects/proj-1/starter-issues",
    )
    .await;
    assert_eq!(post_status, StatusCode::METHOD_NOT_ALLOWED, "{post_body}");

    assert_eq!(db_row_total(&h.data_dir), rows_before);
    assert_eq!(af_call_lines(&h.data_dir), af_before);

    db.disconnect_project_github("proj-1").expect("disconnect");
    let (disc_status, _, disc_body) = request_full(
        h.port(),
        Some(TOKEN),
        "GET",
        "/api/projects/proj-1/starter-issues",
    )
    .await;
    assert_eq!(disc_status, StatusCode::OK, "{disc_body}");
    assert_eq!(disc_body["status"], json!("unlinked"));
    assert_eq!(disc_body["repo"], Value::Null);
    assert_eq!(disc_body["items"], json!([]));

    h.shutdown().await;
}

#[tokio::test]
async fn starter_issues_e2e_auth_readonly_revocation_revalidation_offline_and_project_switch() {
    let h = Harness::start("auth-reval").await;
    let db = h.open_db();
    let dir_a = h.root.join("repo-a");
    let dir_b = h.root.join("repo-b");
    fs::create_dir_all(&dir_a).expect("dir a");
    fs::create_dir_all(&dir_b).expect("dir b");

    let synced_at = rfc3339_offset(30);
    seed_project_with_path(
        &db,
        "proj-a",
        &dir_a,
        Some(json!({ "owner": "org-a", "repo": "app-a" })),
        None,
    );
    seed_project_with_path(
        &db,
        "proj-b",
        &dir_b,
        Some(json!({ "owner": "org-b", "repo": "app-b" })),
        None,
    );
    seed_sync(&db, "proj-a", Some(&synced_at), None);
    seed_sync(&db, "proj-b", Some(&synced_at), None);

    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-a",
            number: 42,
            title: "Issue A-42",
            state: "open",
            url: "https://github.com/org-a/app-a/issues/42",
            body: "SECRET_A",
            synced_at: &synced_at,
        },
    );
    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-b",
            number: 42,
            title: "Issue B-42",
            state: "open",
            url: "https://github.com/org-b/app-b/issues/42",
            body: "SECRET_B",
            synced_at: &synced_at,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-a-42",
            project_id: "proj-a",
            title: Some("Work A"),
            status: "idle",
            issue: Some(json!({ "number": 42, "url": "https://github.com/org-a/app-a/issues/42" })),
            updated_at: &rfc3339_offset(15),
            archived_at: None,
        },
    );
    seed_session(
        &db,
        SessionSeed {
            id: "sess-b-42",
            project_id: "proj-b",
            title: Some("Work B"),
            status: "idle",
            issue: Some(json!({ "number": 42, "url": "https://github.com/org-b/app-b/issues/42" })),
            updated_at: &rfc3339_offset(15),
            archived_at: None,
        },
    );

    let (unauth_status, _, _) =
        request_full(h.port(), None, "GET", "/api/projects/proj-a/starter-issues").await;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);

    let (_, qa_token) = h.pair_token(SCOPE_QA_NODE).await;
    let (qa_status, _, _) = request_full(
        h.port(),
        Some(&qa_token),
        "GET",
        "/api/projects/proj-a/starter-issues",
    )
    .await;
    assert_eq!(qa_status, StatusCode::FORBIDDEN);

    let (ro_id, ro_token) = h.pair_token(SCOPE_MOBILE_READONLY).await;
    let (ro_list_status, _, ro_list_body) = request_full(
        h.port(),
        Some(&ro_token),
        "GET",
        "/api/projects/proj-a/starter-issues",
    )
    .await;
    assert_eq!(ro_list_status, StatusCode::OK, "{ro_list_body}");
    assert_eq!(ro_list_body["items"][0]["number"], json!(42));

    let (ro_inspect_status, _, ro_inspect_body) = request_full(
        h.port(),
        Some(&ro_token),
        "GET",
        "/api/projects/proj-a/starter-issues/42?repo=org-a/app-a",
    )
    .await;
    assert_eq!(ro_inspect_status, StatusCode::OK, "{ro_inspect_body}");
    assert_eq!(ro_inspect_body["valid"], json!(true));

    let (ro_send_status, _, ro_send_body) = request_full(
        h.port(),
        Some(&ro_token),
        "GET",
        "/api/projects/proj-a/starter-issues/42?repo=org-a/app-a&forSend=true",
    )
    .await;
    assert_eq!(ro_send_status, StatusCode::FORBIDDEN, "{ro_send_body}");
    assert_eq!(ro_send_body["error"]["code"], json!("readonly_scope"));

    let (ro_post_status, _, _) =
        request_full(h.port(), Some(&ro_token), "POST", "/api/sessions").await;
    assert_eq!(ro_post_status, StatusCode::FORBIDDEN);

    h.revoke_device(&ro_id).await;
    let (revoked_status, _, _) = request_full(
        h.port(),
        Some(&ro_token),
        "GET",
        "/api/projects/proj-a/starter-issues",
    )
    .await;
    assert_eq!(revoked_status, StatusCode::UNAUTHORIZED);

    let (std_id, std_token) = h.pair_token(SCOPE_MOBILE_STANDARD).await;
    let (reval_ok_status, _, reval_ok_body) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-a/starter-issues/42?repo=org-a/app-a&forSend=true",
    )
    .await;
    assert_eq!(reval_ok_status, StatusCode::OK, "{reval_ok_body}");
    assert_eq!(reval_ok_body["valid"], json!(true));
    assert_eq!(reval_ok_body["status"], json!("ok"));
    assert!(
        !serde_json::to_string(&reval_ok_body)
            .unwrap()
            .contains("SECRET_A")
    );

    let (res_a, res_b) = tokio::join!(
        request_full(
            h.port(),
            Some(&std_token),
            "GET",
            "/api/projects/proj-a/starter-issues"
        ),
        request_full(
            h.port(),
            Some(&std_token),
            "GET",
            "/api/projects/proj-b/starter-issues"
        )
    );
    assert_eq!(res_a.0, StatusCode::OK);
    assert_eq!(res_b.0, StatusCode::OK);
    assert_eq!(res_a.2["repo"], json!("org-a/app-a"));
    assert_eq!(res_a.2["items"][0]["title"], json!("Issue A-42"));
    assert_eq!(res_b.2["repo"], json!("org-b/app-b"));
    assert_eq!(res_b.2["items"][0]["title"], json!("Issue B-42"));

    let (mismatch_status, _, mismatch_body) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-b/starter-issues/42?repo=org-a/app-a&forSend=true",
    )
    .await;
    assert_eq!(mismatch_status, StatusCode::OK, "{mismatch_body}");
    assert_eq!(mismatch_body["valid"], json!(false));
    assert_eq!(mismatch_body["status"], json!("repo_mismatch"));

    seed_issue(
        &db,
        IssueSeed {
            project_id: "proj-a",
            number: 42,
            title: "Issue A-42",
            state: "closed",
            url: "https://github.com/org-a/app-a/issues/42",
            body: "SECRET_A",
            synced_at: &synced_at,
        },
    );
    let (closed_status, _, closed_body) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-a/starter-issues/42?repo=org-a/app-a&forSend=true",
    )
    .await;
    assert_eq!(closed_status, StatusCode::OK, "{closed_body}");
    assert_eq!(closed_body["valid"], json!(false));
    assert_eq!(closed_body["status"], json!("closed"));

    db.set_estop(true).expect("set estop");
    let (estop_status, _, estop_body) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-b/starter-issues/42?repo=org-b/app-b&forSend=true",
    )
    .await;
    assert_eq!(estop_status, StatusCode::FORBIDDEN, "{estop_body}");
    assert_eq!(estop_body["error"]["code"], json!("estop_active"));
    db.set_estop(false).expect("clear estop");

    db.record_github_sync_error("proj-b", "network offline")
        .expect("record offline error");
    let (offline_status, _, offline_body) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-b/starter-issues",
    )
    .await;
    assert_eq!(offline_status, StatusCode::OK, "{offline_body}");
    assert_eq!(offline_body["status"], json!("sync_failed"));
    assert_eq!(offline_body["items"], json!([]));

    let stale_sync = rfc3339_offset(1_200);
    seed_sync(&db, "proj-a", Some(&stale_sync), None);
    let (stale_status, _, stale_body) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-a/starter-issues",
    )
    .await;
    assert_eq!(stale_status, StatusCode::OK, "{stale_body}");
    assert_eq!(stale_body["status"], json!("stale"));
    assert_eq!(stale_body["items"], json!([]));

    h.revoke_device(&std_id).await;
    let (std_revoked_status, _, _) = request_full(
        h.port(),
        Some(&std_token),
        "GET",
        "/api/projects/proj-b/starter-issues",
    )
    .await;
    assert_eq!(std_revoked_status, StatusCode::UNAUTHORIZED);

    h.shutdown().await;
}
