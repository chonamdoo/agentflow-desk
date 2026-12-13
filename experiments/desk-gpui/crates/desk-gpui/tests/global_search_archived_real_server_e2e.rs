#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, ServerTranscriptSearchQuery, StartSessionOutcome, StartSessionRequest,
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
