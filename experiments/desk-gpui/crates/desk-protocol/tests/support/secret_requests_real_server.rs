use desk_protocol::{
    DeskError, RealtimeClient, RealtimeNotice, SecretRequest, SecretRequestAnswer,
    SecretRequestStatus, SecretRequestValues,
};
use serde_json::Value;

use super::*;

const TOKEN: &str = "test-secret-request-owner-token-1234567890";
const PLAINTEXT: &str = "mac-real-server-plaintext-9f8e7d6c";
const WAIT: Duration = Duration::from_secs(20);

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write fake binary");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake binary");
}

fn write_fake_clis(root: &Path, bin: &Path) {
    fs::create_dir_all(bin).expect("create fake bin dir");
    let mail = json!({ "name": "mail", "label": "이메일", "secret": false, "optional": true });
    let key = json!({ "name": "key", "label": "API 키", "secret": true, "optional": false });
    for (name, client_request_id, fields) in [
        ("first", "ask-1", json!([key, mail])),
        ("second", "ask-2", json!([key, mail])),
        ("third", "ask-3", json!([mail])),
    ] {
        let call = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "request_secret",
                "arguments": {
                    "label": "스토어 배포 키를 넣어 주세요",
                    "reason": "5% 배포에 필요해요.",
                    "url": "https://store.example.com/keys",
                    "timeoutMs": 60000,
                    "clientRequestId": client_request_id,
                    "fields": fields
                }
            }
        });
        fs::write(root.join(format!("{name}.json")), call.to_string()).expect("write tool call");
    }
    let script = r#"#!/bin/sh
if [ "${1:-}" = "--version" ]; then printf '2.1.0\n'; exit 0; fi
if [ "${1:-}" = "auth" ]; then printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty"}\n'; exit 0; fi
config=""; previous=""
for arg in "$@"; do
  if [ "$previous" = "--mcp-config" ] && [ -f "$arg" ] && grep -q afdesk_secret "$arg"; then config="$arg"; fi
  previous="$arg"
done
while IFS= read -r line || [ -n "$line" ]; do
  case "$line" in *'"type":"user"'*) break ;; esac
done
if [ -n "$config" ]; then
  url=$(tr -d '\n' < "$config" | sed -E 's/.*"url" *: *"([^"]*)".*/\1/')
  auth=$(tr -d '\n' < "$config" | sed -E 's/.*"Authorization" *: *"([^"]*)".*/\1/')
  for name in first second third; do
    /usr/bin/curl -s --max-time 60 -X POST "$url" -H "Authorization: $auth" -H 'Content-Type: application/json' \
      -H 'Accept: application/json, text/event-stream' --data-binary @"ROOT/$name.json" > "ROOT/$name.part"
    mv "ROOT/$name.part" "ROOT/$name.log"
  done
fi
printf '{"type":"result","subtype":"success","session_id":"mac-secret-session","result":"done"}\n'
"#
    .replace("ROOT", &root.display().to_string());
    write_executable(&bin.join("claude"), &script);
    write_executable(&bin.join("codex"), "#!/bin/sh\nexit 1\n");
    write_executable(&bin.join("agy"), "#!/bin/sh\nexit 1\n");
    write_executable(&bin.join("security"), "#!/bin/sh\nexit 44\n");
}

async fn spawn_server(root: &Path) -> (ChildGuard, String) {
    let (server_bin, migrations_dir) = resolve_server_and_migrations();
    let bin = root.join("fake-bin");
    write_fake_clis(root, &bin);
    for dir in ["data", "home", "lock", "project", "af-state"] {
        fs::create_dir_all(root.join(dir)).expect("create server dir");
    }
    let token_file = root.join("token");
    fs::write(&token_file, TOKEN).expect("write token file");
    fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).expect("chmod token");
    let power_state = root.join("power-state.json");
    fs::write(
        &power_state,
        r#"{"darkWake":false,"settled":true,"epoch":1}"#,
    )
    .expect("write power state");
    let port = pick_free_port();
    let child = Command::new(server_bin)
        .args(["--host", "127.0.0.1", "--version", "0.1.0-secret-e2e"])
        .args(["--port", &port.to_string()])
        .args([
            "--instance-id",
            &format!("secret-e2e-{}", std::process::id()),
        ])
        .arg("--token-file")
        .arg(&token_file)
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--migrations-dir")
        .arg(migrations_dir)
        .env_clear()
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
        )
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env("XDG_STATE_HOME", root.join("xdg-state"))
        .env("AFDESK_TEST", "1")
        .env("AFDESK_TEST_PROVIDER_BIN", bin.join("claude"))
        .env("AFDESK_TEST_POWER_STATE_FILE", &power_state)
        .env("AGENT_FLOW_STATE_ROOT", root.join("af-state"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let guard = ChildGuard(child);
    let base_url = format!("http://127.0.0.1:{port}");
    let deadline = Instant::now() + WAIT;
    while !DeskClient::probe_health(&base_url)
        .await
        .is_ok_and(|health| health.ok)
    {
        assert!(Instant::now() < deadline, "server did not become healthy");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    (guard, base_url)
}

async fn owner_post(base_url: &str, path: &str, body: Value) -> Value {
    let response = reqwest::Client::builder()
        .gzip(false)
        .build()
        .unwrap()
        .post(format!("{base_url}{path}"))
        .bearer_auth(TOKEN)
        .json(&body)
        .send()
        .await
        .expect("owner POST");
    let status = response.status();
    let text = response.text().await.expect("owner POST body");
    assert!(status.is_success(), "POST {path}: {status} {text}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

async fn owner_get_text(base_url: &str, path: &str) -> String {
    reqwest::Client::builder()
        .gzip(false)
        .build()
        .unwrap()
        .get(format!("{base_url}{path}"))
        .bearer_auth(TOKEN)
        .send()
        .await
        .expect("owner GET")
        .error_for_status()
        .expect("owner GET status")
        .text()
        .await
        .expect("owner GET body")
}

async fn next_pending(client: &DeskClient, session_id: &str) -> SecretRequest {
    let deadline = Instant::now() + WAIT;
    loop {
        let listed = client
            .list_secret_requests(session_id)
            .await
            .expect("list secret requests");
        if let Some(request) = listed
            .into_iter()
            .find(|request| request.status == SecretRequestStatus::Pending)
        {
            return request;
        }
        assert!(Instant::now() < deadline, "no pending secret request");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_file(path: &Path) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Ok(text) = fs::read_to_string(path) {
            return text;
        }
        assert!(Instant::now() < deadline, "missing {}", path.display());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_update(
    notices: &mut tokio::sync::broadcast::Receiver<RealtimeNotice>,
    expected: &RealtimeNotice,
) {
    tokio::time::timeout(WAIT, async {
        while &notices.recv().await.expect("realtime notice") != expected {}
    })
    .await
    .expect("secret request update over /ws");
}

fn save(value: &str) -> SecretRequestAnswer {
    let mut values = SecretRequestValues::default();
    values.insert("key", value.to_string());
    SecretRequestAnswer::Save(values)
}

fn assert_no_plaintext_on_disk(dir: &Path) {
    for entry in fs::read_dir(dir).expect("read server dir") {
        let path = entry.expect("server dir entry").path();
        if path.is_dir() {
            assert_no_plaintext_on_disk(&path);
        } else if let Ok(bytes) = fs::read(&path) {
            assert!(
                !bytes
                    .windows(PLAINTEXT.len())
                    .any(|window| window == PLAINTEXT.as_bytes()),
                "plaintext in {}",
                path.display()
            );
        }
    }
}

#[tokio::test]
async fn secret_request_is_answered_once_and_the_mobile_setting_persists_on_the_real_server() {
    let tmp = TempDirGuard::new();
    let root = tmp.path();
    let (_server, base_url) = spawn_server(root).await;
    let client =
        DeskClient::new(DeskConfig::new(&base_url, TOKEN).expect("DeskConfig")).expect("client");
    owner_post(&base_url, "/api/setup/complete", json!({})).await;

    for requested in [None, Some(true), Some(false)] {
        if let Some(value) = requested {
            let patched = client
                .patch_settings_document(&json!({ "mobile": { "allowSecretRequests": value } }))
                .await
                .expect("PATCH mobile.allowSecretRequests");
            assert_eq!(patched.mobile.allow_secret_requests, value);
        }
        let read = client.get_settings_document().await.expect("read settings");
        assert_eq!(
            read.mobile.allow_secret_requests,
            requested.unwrap_or_default()
        );
    }

    let project = owner_post(
        &base_url,
        "/api/projects",
        json!({
            "name": "mac-secret",
            "source": { "type": "local", "path": root.join("project") }
        }),
    )
    .await;
    let session = owner_post(
        &base_url,
        "/api/sessions",
        json!({
            "projectId": project["project"]["id"],
            "role": "agent",
            "provider": "claude",
            "purpose": "mac-secret"
        }),
    )
    .await;
    let session_id = session["sessionId"].as_str().expect("session id");
    let realtime = RealtimeClient::new(client.clone())
        .start()
        .await
        .expect("start realtime");
    let mut notices = realtime.subscribe_notices();
    owner_post(
        &base_url,
        &format!("/api/sessions/{session_id}/messages"),
        json!({ "text": "deploy" }),
    )
    .await;

    let request = next_pending(&client, session_id).await;
    assert_eq!(request.label, "스토어 배포 키를 넣어 주세요");
    assert_eq!(
        request.url.as_deref(),
        Some("https://store.example.com/keys")
    );
    assert_eq!(
        request
            .fields
            .iter()
            .map(|field| (field.name.as_str(), field.secret, field.optional))
            .collect::<Vec<_>>(),
        [("key", true, false), ("mail", false, true)]
    );
    let update = |request: &SecretRequest, status| RealtimeNotice::SessionSecretRequestUpdated {
        session_id: session_id.to_string(),
        request_id: Some(request.request_id.clone()),
        status,
    };
    let answered = client
        .answer_secret_request(session_id, &request.request_id, save(PLAINTEXT))
        .await
        .expect("owner answer");
    assert_eq!(answered.status, SecretRequestStatus::Saved);
    assert!(answered.answered_at.is_some());
    wait_for_update(&mut notices, &update(&request, SecretRequestStatus::Saved)).await;

    let twice = client
        .answer_secret_request(session_id, &request.request_id, save(PLAINTEXT))
        .await
        .expect_err("second answer must be refused");
    assert!(matches!(twice, DeskError::HttpStatus { status: 409, .. }));
    assert_eq!(twice.api_error_code().as_deref(), Some("already_answered"));
    assert!(!format!("{twice} {twice:?}").contains(PLAINTEXT));

    let second = next_pending(&client, session_id).await;
    assert_ne!(second.request_id, request.request_id);
    let missing = client
        .answer_secret_request(session_id, &second.request_id, save(" "))
        .await
        .expect_err("blank value must be refused");
    assert!(matches!(missing, DeskError::HttpStatus { status: 400, .. }));
    let declined = client
        .answer_secret_request(session_id, &second.request_id, SecretRequestAnswer::Decline)
        .await
        .expect("owner decline");
    assert_eq!(declined.status, SecretRequestStatus::Declined);
    wait_for_update(
        &mut notices,
        &update(&second, SecretRequestStatus::Declined),
    )
    .await;

    let third = next_pending(&client, session_id).await;
    assert!(third.fields.iter().all(|field| field.optional));
    let empty = client
        .answer_secret_request(
            session_id,
            &third.request_id,
            SecretRequestAnswer::Save(SecretRequestValues::default()),
        )
        .await
        .expect("save with every optional field left empty");
    assert_eq!(empty.status, SecretRequestStatus::Saved);

    let first_tool = wait_for_file(&root.join("first.log")).await;
    assert!(first_tool.contains("secret-ref:"), "{first_tool}");
    let second_tool = wait_for_file(&root.join("second.log")).await;
    assert!(!second_tool.contains("secret-ref:"), "{second_tool}");
    let listed = owner_get_text(
        &base_url,
        &format!("/api/sessions/{session_id}/secret-requests"),
    )
    .await;
    assert!(listed.contains(&request.request_id));
    let detail = owner_get_text(&base_url, &format!("/api/sessions/{session_id}")).await;
    let opened = client
        .get_session_snapshot(session_id, None)
        .await
        .expect("open the session");
    assert!(opened.turns.iter().any(|turn| turn.id == request.turn_id));
    for text in [first_tool, second_tool, listed, detail] {
        assert!(!text.contains(PLAINTEXT));
    }
    let settled = client
        .list_secret_requests(session_id)
        .await
        .expect("list settled requests");
    assert_eq!(
        settled
            .iter()
            .map(|request| request.status)
            .collect::<Vec<_>>(),
        [
            SecretRequestStatus::Saved,
            SecretRequestStatus::Declined,
            SecretRequestStatus::Saved
        ]
    );
    realtime.shutdown().await;
    assert_no_plaintext_on_disk(&root.join("data"));
}
