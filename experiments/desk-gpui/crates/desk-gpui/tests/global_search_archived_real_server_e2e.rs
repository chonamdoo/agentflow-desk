#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::io::{BufRead, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, DeskError, ServerTranscriptSearchQuery, StartSessionOutcome,
    StartSessionRequest, WhenBusy,
};

struct TempServer {
    child: Child,
    home: PathBuf,
    url: String,
    token: String,
}

impl Drop for TempServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn spawn_real_server() -> TempServer {
    let bin = test_server_bin::af_desk_server_bin();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let home = std::env::temp_dir().join(format!("af-c02-e2e-{}-{nanos}", std::process::id()));
    let lock_dir = home.join("lock");
    let data_dir = home.join("data");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    let migrations_dir = test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let token = format!("c02-e2e-token-{nanos}");

    let mut child = Command::new(&bin)
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TOKEN", &token)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    TempServer {
        child,
        home,
        url,
        token,
    }
}

#[test]
fn real_server_c02_archived_session_excluded_by_explicit_false_and_included_by_true_or_default() {
    let srv = spawn_real_server();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");

    let session_id = rt.block_on(async {
        let outcome = client
            .start_session_with_input(
                &StartSessionRequest {
                    provider: Some("claude".to_string()),
                    purpose: Some("C02 archive search E2E".to_string()),
                    title: Some("C02 Archive Target".to_string()),
                    create_worktree: Some(false),
                    ..Default::default()
                },
                Some("C02-UNIQUE-ARCHIVE-FILTER-TOKEN"),
                &[],
            )
            .await
            .expect("start session with searchable input");
        match outcome {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected StartSessionOutcome: {other:?}"),
        }
    });

    let active_before = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "C02-UNIQUE-ARCHIVE-FILTER-TOKEN".to_string(),
                project_id: None,
                session_id: None,
                include_archived: Some(false),
                limit: Some(20),
                cursor: None,
            }),
        )
        .expect("active search before archive");
    assert_eq!(active_before.hits.len(), 1);
    assert_eq!(active_before.hits[0].session_id, session_id);

    rt.block_on(client.archive_session(&session_id, false))
        .expect("archive session");

    let active_after = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "C02-UNIQUE-ARCHIVE-FILTER-TOKEN".to_string(),
                project_id: None,
                session_id: None,
                include_archived: Some(false),
                limit: Some(20),
                cursor: None,
            }),
        )
        .expect("active search after archive");
    assert!(active_after.hits.is_empty());

    let explicit_true = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery {
                q: "C02-UNIQUE-ARCHIVE-FILTER-TOKEN".to_string(),
                project_id: None,
                session_id: None,
                include_archived: Some(true),
                limit: Some(20),
                cursor: None,
            }),
        )
        .expect("explicit includeArchived=true search after archive");
    assert_eq!(explicit_true.hits.len(), 1);
    assert_eq!(explicit_true.hits[0].session_id, session_id);

    let omitted_default = rt
        .block_on(
            client.search_transcripts_server(&ServerTranscriptSearchQuery::new(
                "C02-UNIQUE-ARCHIVE-FILTER-TOKEN",
            )),
        )
        .expect("omitted includeArchived preserves server default true");
    assert_eq!(omitted_default.hits.len(), 1);
    assert_eq!(omitted_default.hits[0].session_id, session_id);
}

fn spawn_real_server_with_home(home: &Path, token: &str) -> (Child, String) {
    let bin = test_server_bin::af_desk_server_bin();
    let lock_dir = home.join("lock");
    let data_dir = home.join("data");
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&bin_dir).expect("create bin_dir");

    let mut providers = serde_json::Map::new();
    for provider in ["claude", "codex", "agy"] {
        let stub = bin_dir.join(provider);
        let script = match provider {
            "claude" => {
                "#!/bin/sh\nprintf '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok-claude\",\"session_id\":\"stub-claude\"}\\n'\nexit 0\n"
            }
            "codex" => {
                "#!/bin/sh\nprintf '{\"type\":\"thread.started\",\"thread_id\":\"stub-codex\"}\\n{\"type\":\"item.completed\",\"item\":{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"ok-codex\"}}\\n{\"type\":\"turn.completed\"}\\n'\nexit 0\n"
            }
            _ => "#!/bin/sh\nexit 0\n",
        };
        std::fs::write(&stub, script).expect("write provider stub");
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755))
            .expect("chmod provider stub");
        providers.insert(
            provider.to_string(),
            serde_json::json!({ "path": stub.display().to_string() }),
        );
    }
    std::fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::json!({ "schema": 1, "providers": providers }).to_string(),
    )
    .expect("write tools.lock.json");

    let migrations_dir = test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let mut child = Command::new(&bin)
        .env("HOME", home)
        .env("AFDESK_HOME", home)
        .env("AF_DESK_HOME", home)
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    let mut line = String::new();
    let mut bound_url = None;
    for _ in 0..40 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read server ready line");
        if n == 0 {
            break;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(u) = val.get("url").and_then(serde_json::Value::as_str)
        {
            bound_url = Some(u.to_string());
            break;
        }
    }
    let url = bound_url.expect("af-desk-server did not emit ready JSON");
    (child, url)
}

fn json_request(
    method: &str,
    base_url: &str,
    token: &str,
    path: &str,
    body: Option<&serde_json::Value>,
) -> (u16, serde_json::Value) {
    let addr = base_url
        .strip_prefix("http://")
        .expect("http:// base_url")
        .trim_end_matches('/');
    let mut stream = TcpStream::connect(addr).expect("connect test server");
    let payload = body.map(serde_json::Value::to_string).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).expect("write request");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read response");
    let (head, resp_body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("http status");
    let val = serde_json::from_str::<serde_json::Value>(resp_body).unwrap_or_default();
    (status, val)
}

#[test]
fn real_server_c02_3_three_providers_rename_pin_search_archive_409_restore_reconnect() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let home = std::env::temp_dir().join(format!("af-c02-3-3prov-{}-{nanos}", std::process::id()));
    let repo_dir = home.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("create repo_dir");
    let token = format!("c02-3-3prov-token-{nanos}");
    let (mut child, url) = spawn_real_server_with_home(&home, &token);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let client =
        DeskClient::new(DeskConfig::new(url.clone(), token.clone()).expect("config")).expect("cli");

    let (st_proj, proj_val) = json_request(
        "POST",
        &url,
        &token,
        "/api/projects",
        Some(&serde_json::json!({
            "name": "C02-3 Project",
            "path": repo_dir.display().to_string()
        })),
    );
    assert_eq!(st_proj, 201, "{proj_val}");
    let project_id = proj_val["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let (st_pin, pin_val) = json_request(
        "PATCH",
        &url,
        &token,
        &format!("/api/projects/{project_id}"),
        Some(&serde_json::json!({ "pinned": true })),
    );
    assert_eq!(st_pin, 200, "{pin_val}");

    let (st_agy_ro, agy_ro_val) = json_request(
        "POST",
        &url,
        &token,
        "/api/sessions",
        Some(&serde_json::json!({
            "projectId": project_id,
            "provider": "agy",
            "role": "pm",
            "purpose": "C02-3 agy read-only refusal comparison",
            "title": "Agy PM Refusal",
            "input": { "text": "C02-3-AGY-RO-REFUSAL", "attachments": [] },
            "workspace": { "mode": "none" }
        })),
    );
    assert_eq!(st_agy_ro, 503, "agy pm must fail closed 503: {agy_ro_val}");
    assert_eq!(agy_ro_val["error"]["code"], "capability_unavailable");
    assert_eq!(agy_ro_val["error"]["capability"], "providers.agy_read_only");
    println!(
        "C02_3_AGY_RO_REFUSAL_VERIFIED status={st_agy_ro} code={} capability={}",
        agy_ro_val["error"]["code"], agy_ro_val["error"]["capability"]
    );

    let mut sessions = Vec::new();
    for (provider, role) in [("claude", "agent"), ("codex", "agent"), ("agy", "worker")] {
        let marker = format!("C02-3-MARKER-{}", provider.to_uppercase());
        let renamed_title = format!("Renamed {provider} Session");
        let (st_start, start_val) = json_request(
            "POST",
            &url,
            &token,
            "/api/sessions",
            Some(&serde_json::json!({
                "projectId": project_id,
                "provider": provider,
                "role": role,
                "autonomy": "supervised",
                "purpose": format!("C02-3 {provider}"),
                "title": format!("Initial {provider}"),
                "input": { "text": marker, "attachments": [] },
                "workspace": { "mode": "none" }
            })),
        );
        assert!(
            st_start == 200 || st_start == 201 || st_start == 202,
            "start_session {provider} ({role}) status={st_start}: {start_val}"
        );
        let sid = start_val["sessionId"]
            .as_str()
            .or_else(|| start_val["session"]["id"].as_str())
            .unwrap_or_else(|| panic!("missing sessionId for {provider}: {start_val}"))
            .to_string();

        let (st_ren, ren_val) = json_request(
            "PATCH",
            &url,
            &token,
            &format!("/api/sessions/{sid}"),
            Some(&serde_json::json!({ "title": renamed_title })),
        );
        assert_eq!(st_ren, 200, "rename {provider}: {ren_val}");
        sessions.push((provider, role, sid, marker, renamed_title));
    }

    for (provider, role, sid, marker, _) in &sessions {
        let active_hit = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(false),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("active search before archive");
        assert_eq!(active_hit.hits.len(), 1, "{provider} active hit len");
        assert_eq!(&active_hit.hits[0].session_id, sid, "{provider} isolation");

        rt.block_on(client.archive_session(sid, false))
            .unwrap_or_else(|e| panic!("archive {provider}: {e}"));

        let excluded = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(false),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("includeArchived=false after archive");
        assert!(
            excluded.hits.is_empty(),
            "{provider} archived hit leaked when includeArchived=false"
        );

        let included = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(true),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("includeArchived=true after archive");
        assert_eq!(included.hits.len(), 1, "{provider} includeArchived=true");
        assert_eq!(&included.hits[0].session_id, sid);

        let omitted = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery::new(marker.clone())),
            )
            .expect("omitted includeArchived after archive");
        assert_eq!(omitted.hits.len(), 1, "{provider} omitted includeArchived");
        assert_eq!(&omitted.hits[0].session_id, sid);

        if *role == "agent" {
            let write_err = rt
                .block_on(client.send_session_message(sid, "must fail 409", WhenBusy::Queue))
                .expect_err("archived agent session write must fail with 409");
            match write_err {
                DeskError::HttpStatus { status, message } => {
                    assert_eq!(status, 409, "{provider} archived write must be 409");
                    assert_eq!(
                        serde_json::from_str::<serde_json::Value>(&message)
                            .expect("archive error response")["error"]["code"],
                        "session_archived",
                        "{provider} archived agent write must return session_archived: {message}"
                    );
                }
                other => panic!("{provider} expected HttpStatus 409, got {other:?}"),
            }
            println!(
                "C02_3_ARCHIVED_409_VERIFIED provider={provider} role={role} code=session_archived"
            );
        }

        if *provider != "agy" {
            let (st_un, un_val) = json_request(
                "POST",
                &url,
                &token,
                &format!("/api/sessions/{sid}/unarchive"),
                Some(&serde_json::json!({})),
            );
            assert_eq!(st_un, 200, "unarchive {provider}: {un_val}");
            let restored = rt
                .block_on(
                    client.search_transcripts_server(&ServerTranscriptSearchQuery {
                        q: marker.clone(),
                        project_id: Some(project_id.clone()),
                        session_id: None,
                        include_archived: Some(false),
                        limit: Some(20),
                        cursor: None,
                    }),
                )
                .expect("active search after restore");
            assert_eq!(restored.hits.len(), 1, "{provider} restored hit");
            assert_eq!(&restored.hits[0].session_id, sid);
        }
    }

    let mut role_sessions = Vec::new();
    for provider in ["claude", "codex"] {
        let marker = format!("C02-3-ROLE-PM-MARKER-{}", provider.to_uppercase());
        let (st_start, start_val) = json_request(
            "POST",
            &url,
            &token,
            "/api/sessions",
            Some(&serde_json::json!({
                "projectId": project_id,
                "provider": provider,
                "role": "pm",
                "autonomy": "supervised",
                "purpose": format!("C02-3 role pm {provider}"),
                "title": format!("Role PM {provider}"),
                "input": { "text": marker, "attachments": [] },
                "workspace": { "mode": "none" }
            })),
        );
        assert!(
            st_start == 200 || st_start == 201 || st_start == 202,
            "start_session {provider} (pm) status={st_start}: {start_val}"
        );
        let pm_sid = start_val["sessionId"]
            .as_str()
            .or_else(|| start_val["session"]["id"].as_str())
            .unwrap_or_else(|| panic!("missing pm sessionId for {provider}: {start_val}"))
            .to_string();
        assert_eq!(
            start_val["session"]["role"].as_str(),
            Some("pm"),
            "{provider} role session must be pm: {start_val}"
        );

        let pm_active = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(false),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("active search for pm before archive");
        assert_eq!(pm_active.hits.len(), 1, "{provider} pm active hit len");
        assert_eq!(pm_active.hits[0].session_id, pm_sid);

        rt.block_on(client.archive_session(&pm_sid, false))
            .unwrap_or_else(|e| panic!("archive pm {provider}: {e}"));

        let pm_excluded = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(false),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("pm includeArchived=false after archive");
        assert!(
            pm_excluded.hits.is_empty(),
            "{provider} archived pm hit leaked when includeArchived=false"
        );

        let pm_included = rt
            .block_on(
                client.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(true),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("pm includeArchived=true after archive");
        assert_eq!(pm_included.hits.len(), 1, "{provider} pm included hit");
        assert_eq!(pm_included.hits[0].session_id, pm_sid);

        let write_err = rt
            .block_on(client.send_session_message(&pm_sid, "must fail 409", WhenBusy::Queue))
            .expect_err("archived pm session write must fail with 409");
        match write_err {
            DeskError::HttpStatus { status, message } => {
                assert_eq!(status, 409, "{provider} archived pm write must be 409");
                assert_eq!(
                    serde_json::from_str::<serde_json::Value>(&message)
                        .expect("archive error response")["error"]["code"],
                    "role_session_archived",
                    "{provider} archived pm write must return role_session_archived: {message}"
                );
            }
            other => panic!("{provider} expected HttpStatus 409, got {other:?}"),
        }

        let (st_un, un_val) = json_request(
            "POST",
            &url,
            &token,
            &format!("/api/sessions/{pm_sid}/unarchive"),
            Some(&serde_json::json!({})),
        );
        assert_eq!(st_un, 409, "archived pm unarchive {provider}: {un_val}");
        assert_eq!(
            un_val["error"]["code"], "role_session_archived",
            "archived pm unarchive code {provider}: {un_val}"
        );
        println!(
            "C02_3_ARCHIVED_409_VERIFIED provider={provider} role=pm code=role_session_archived"
        );
        role_sessions.push((provider, pm_sid, marker));
    }

    let _ = child.kill();
    let _ = child.wait();
    let (mut child2, url2) = spawn_real_server_with_home(&home, &token);
    let client2 = DeskClient::new(DeskConfig::new(url2.clone(), token.clone()).expect("config2"))
        .expect("client2");
    let snap2 = rt
        .block_on(client2.get_snapshot())
        .expect("snapshot after restart");
    assert!(
        snap2
            .projects
            .iter()
            .any(|p| p.id == project_id && p.pinned),
        "pinned project must persist across reconnect"
    );
    for (provider, _role, sid, marker, renamed_title) in &sessions {
        let post_active = rt
            .block_on(
                client2.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(false),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("post-reconnect active search");
        if *provider == "agy" {
            assert!(
                post_active.hits.is_empty(),
                "archived agy session must stay excluded after reconnect"
            );
            let post_archived = rt
                .block_on(
                    client2.search_transcripts_server(&ServerTranscriptSearchQuery {
                        q: marker.clone(),
                        project_id: Some(project_id.clone()),
                        session_id: None,
                        include_archived: Some(true),
                        limit: Some(20),
                        cursor: None,
                    }),
                )
                .expect("post-reconnect archived search");
            assert_eq!(post_archived.hits.len(), 1);
            assert_eq!(&post_archived.hits[0].session_id, sid);
            let (st_un, un_val) = json_request(
                "POST",
                &url2,
                &token,
                &format!("/api/sessions/{sid}/unarchive"),
                Some(&serde_json::json!({})),
            );
            assert_eq!(st_un, 200, "unarchive agy after reconnect: {un_val}");
            let agy_restored = rt
                .block_on(
                    client2.search_transcripts_server(&ServerTranscriptSearchQuery {
                        q: marker.clone(),
                        project_id: Some(project_id.clone()),
                        session_id: None,
                        include_archived: Some(false),
                        limit: Some(20),
                        cursor: None,
                    }),
                )
                .expect("agy active search after restore");
            assert_eq!(agy_restored.hits.len(), 1);
            assert_eq!(&agy_restored.hits[0].session_id, sid);
            let snap_after = rt
                .block_on(client2.get_snapshot())
                .expect("snapshot after agy restore");
            let found_agy = snap_after
                .sessions
                .iter()
                .find(|s| &s.id == sid)
                .expect("agy session missing after restore");
            assert_eq!(found_agy.title.as_deref(), Some(renamed_title.as_str()));
        } else {
            assert_eq!(post_active.hits.len(), 1, "{provider} post-reconnect hit");
            assert_eq!(&post_active.hits[0].session_id, sid);
            let found = snap2
                .sessions
                .iter()
                .find(|s| &s.id == sid)
                .unwrap_or_else(|| panic!("{provider} session missing after reconnect"));
            assert_eq!(found.title.as_deref(), Some(renamed_title.as_str()));
        }
    }
    for (provider, pm_sid, marker) in &role_sessions {
        let pm_post_active = rt
            .block_on(
                client2.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(false),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("pm post-reconnect active search");
        assert!(
            pm_post_active.hits.is_empty(),
            "archived pm {provider} session must stay excluded after reconnect"
        );
        let pm_post_archived = rt
            .block_on(
                client2.search_transcripts_server(&ServerTranscriptSearchQuery {
                    q: marker.clone(),
                    project_id: Some(project_id.clone()),
                    session_id: None,
                    include_archived: Some(true),
                    limit: Some(20),
                    cursor: None,
                }),
            )
            .expect("pm post-reconnect archived search");
        assert_eq!(pm_post_archived.hits.len(), 1);
        assert_eq!(&pm_post_archived.hits[0].session_id, pm_sid);
        let (st_un, un_val) = json_request(
            "POST",
            &url2,
            &token,
            &format!("/api/sessions/{pm_sid}/unarchive"),
            Some(&serde_json::json!({})),
        );
        assert_eq!(
            st_un, 409,
            "archived pm unarchive after reconnect {provider}: {un_val}"
        );
        assert_eq!(
            un_val["error"]["code"], "role_session_archived",
            "archived pm unarchive code after reconnect {provider}: {un_val}"
        );
    }
    let _ = child2.kill();
    let _ = child2.wait();
    let _ = std::fs::remove_dir_all(&home);
}
