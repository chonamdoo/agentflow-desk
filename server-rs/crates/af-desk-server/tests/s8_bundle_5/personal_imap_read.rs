#![forbid(unsafe_code)]
use super::personal_host_helper as host;
pub use super::support;

use af_desk_db::{
    DeskDb,
    personal_connections::{ReadContext, ReadPrincipal},
};
use af_desk_server::{
    personal_connections::{ReadError, imap},
    routes_batch3::Batch3Context,
    server::RunningServer,
    vault::{AFDESK_VAULT_KEY_ENV, InMemoryKeyStore},
};
use af_journey_runner::sandbox::FORBIDDEN_EXACT_ENV_KEYS;
use host::{TOKEN, spawn_test_server, temp_root};
use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use std::{
    fs,
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

const TEST_APP_PASSWORD: &str = "imap-app-secret-99887766-do-not-leak";
const TEST_USER: &str = "user@example.test";
const TEST_HOST: &str = "imap.example.test";

struct SyntheticImapServer {
    child: Child,
    addr: SocketAddr,
    ca_cert: PathBuf,
    control_path: PathBuf,
    log_path: PathBuf,
}

impl Drop for SyntheticImapServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn generate_self_signed_cert(dir: &Path, cn: &str, name: &str) -> (PathBuf, PathBuf) {
    let cert_path = dir.join(format!("{name}.crt"));
    let key_path = dir.join(format!("{name}.key"));
    let san = format!("DNS:{cn}");
    let status = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            key_path.to_str().unwrap(),
            "-out",
            cert_path.to_str().unwrap(),
            "-days",
            "1",
            "-subj",
            &format!("/CN={cn}"),
            "-addext",
            &format!("subjectAltName={san}"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    (cert_path, key_path)
}

const SYNTHETIC_IMAP_PY: &str = r#"
import base64
import json
import os
import socket
import ssl
import sys
import threading

port = int(sys.argv[1])
cert_file = sys.argv[2]
key_file = sys.argv[3]
control_path = sys.argv[4]
log_path = sys.argv[5]
plain_tcp = sys.argv[6] == "plain"

lock = threading.Lock()

def load_state():
    with open(control_path, "r", encoding="utf-8") as f:
        return json.load(f)

def log_cmd(entry):
    with lock:
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(json.dumps(entry, ensure_ascii=False) + "\n")

def read_line(conn):
    buf = bytearray()
    while True:
        ch = conn.recv(1)
        if not ch:
            return None
        buf.extend(ch)
        if buf.endswith(b"\n"):
            return bytes(buf).rstrip(b"\r\n").decode("utf-8", errors="replace")

def read_exact(conn, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            return None
        buf.extend(chunk)
    return bytes(buf)

def send_all(conn, data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    conn.sendall(data)

def parse_literal_len(line):
    t = line.strip()
    if t.endswith("}"):
        idx = t.rfind("{")
        if idx != -1:
            num = t[idx+1:-1].rstrip("+")
            if num.isdigit():
                return int(num)
    return None

def handle_client(raw_conn):
    conn = raw_conn
    try:
        if not plain_tcp:
            ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.load_cert_chain(certfile=cert_file, keyfile=key_file)
            conn = ctx.wrap_socket(raw_conn, server_side=True)
        send_all(conn, "* OK Synthetic IMAP4rev1 ready\r\n")
        authed = False
        selected_box = None
        while True:
            line = read_line(conn)
            if line is None:
                break
            parts = line.split(" ", 2)
            if len(parts) < 2:
                continue
            tag = parts[0]
            cmd = parts[1].upper()
            rest = parts[2] if len(parts) > 2 else ""

            if cmd == "LOGIN":
                lit1 = parse_literal_len(rest)
                if lit1 is not None:
                    send_all(conn, "+ Ready for username\r\n")
                    user_bytes = read_exact(conn, lit1)
                    if user_bytes is None:
                        break
                    after_user = read_line(conn)
                    if after_user is None:
                        break
                    lit2 = parse_literal_len(after_user)
                    if lit2 is None:
                        send_all(conn, f"{tag} BAD Expected password literal\r\n")
                        continue
                    send_all(conn, "+ Ready for password\r\n")
                    pass_bytes = read_exact(conn, lit2)
                    if pass_bytes is None:
                        break
                    _ = read_line(conn)
                    user = user_bytes.decode("utf-8", errors="replace")
                    pw = pass_bytes.decode("utf-8", errors="replace")
                else:
                    args = rest.split(" ", 1)
                    user = args[0].strip('"')
                    pw = args[1].strip('"') if len(args) > 1 else ""
                log_cmd({"cmd": "LOGIN", "user": user})
                st = load_state()
                if st.get("reject_auth") or user != st["user"] or pw != st["password"]:
                    send_all(conn, f"{tag} NO [AUTHENTICATIONFAILED] Authentication failed\r\n")
                else:
                    authed = True
                    send_all(conn, f"{tag} OK LOGIN completed\r\n")
            elif cmd in ("EXAMINE", "SELECT"):
                lit = parse_literal_len(rest)
                if lit is not None:
                    send_all(conn, "+ Ready for mailbox\r\n")
                    box_bytes = read_exact(conn, lit)
                    if box_bytes is None:
                        break
                    _ = read_line(conn)
                    box = box_bytes.decode("utf-8", errors="replace")
                else:
                    box = rest.strip().strip('"')
                log_cmd({"cmd": cmd, "mailbox": box})
                if not authed:
                    send_all(conn, f"{tag} NO Not authenticated\r\n")
                    continue
                st = load_state()
                mailboxes = st.get("mailboxes", {})
                if st.get("reject_select") or box not in mailboxes:
                    send_all(conn, f"{tag} NO Mailbox does not exist\r\n")
                    continue
                selected_box = box
                mb = mailboxes[box]
                uv = mb["uid_validity"]
                msgs = mb["messages"]
                send_all(conn, f"* {len(msgs)} EXISTS\r\n")
                send_all(conn, f"* OK [UIDVALIDITY {uv}] UIDs valid\r\n")
                send_all(conn, f"{tag} OK [READ-ONLY] {cmd} completed\r\n")
            elif cmd == "UID":
                log_cmd({"cmd": "UID", "args": rest})
                if not authed or selected_box is None:
                    send_all(conn, f"{tag} NO Select mailbox first\r\n")
                    continue
                st = load_state()
                mb = st["mailboxes"][selected_box]
                msgs = mb["messages"]
                upper_rest = rest.upper()
                if upper_rest.startswith("SEARCH"):
                    if "UID " in upper_rest:
                        rng = upper_rest.split("UID ", 1)[1].split(" ", 1)[0]
                        low = int(rng.split(":", 1)[0]) if rng.split(":", 1)[0].isdigit() else 1
                        matched = [m["uid"] for m in msgs if m["uid"] >= low]
                    else:
                        matched = [m["uid"] for m in msgs]
                    uids = " ".join(str(u) for u in matched)
                    if uids:
                        send_all(conn, f"* SEARCH {uids}\r\n")
                    else:
                        send_all(conn, "* SEARCH\r\n")
                    send_all(conn, f"{tag} OK UID SEARCH completed\r\n")
                elif upper_rest.startswith("FETCH"):
                    after_fetch = rest[6:].strip()
                    uid_part, spec_part = after_fetch.split(" ", 1)
                    wanted = {int(x) for x in uid_part.split(",") if x.isdigit()}
                    spec_upper = spec_part.upper()
                    if "BODY[" in spec_upper and "BODY.PEEK[" not in spec_upper:
                        log_cmd({"cmd": "SEEN_MUTATION", "uids": sorted(wanted)})
                    is_header = "HEADER.FIELDS" in spec_upper
                    cap = None
                    if "<0." in spec_upper:
                        seg = spec_upper.split("<0.", 1)[1].split(">", 1)[0]
                        if seg.isdigit():
                            cap = int(seg)
                    for idx, m in enumerate(msgs, start=1):
                        if m["uid"] not in wanted:
                            continue
                        if is_header:
                            payload = m["headers"].encode("utf-8")
                            hdr = f'* {idx} FETCH (UID {m["uid"]} INTERNALDATE "{m["internal_date"]}" BODY[HEADER.FIELDS (SUBJECT FROM DATE)] {{{len(payload)}}}\r\n'
                            send_all(conn, hdr.encode("utf-8") + payload + b")\r\n")
                        else:
                            payload = m["raw_body"].encode("utf-8")
                            if cap is not None:
                                payload = payload[:cap]
                            hdr = f'* {idx} FETCH (UID {m["uid"]} INTERNALDATE "{m["internal_date"]}" BODY[]<0> {{{len(payload)}}}\r\n'
                            send_all(conn, hdr.encode("utf-8") + payload + b")\r\n")
                    send_all(conn, f"{tag} OK UID FETCH completed\r\n")
                else:
                    send_all(conn, f"{tag} BAD Unsupported UID command\r\n")
            elif cmd == "STORE":
                log_cmd({"cmd": "STORE", "args": rest})
                send_all(conn, f"{tag} NO Read-only\r\n")
            elif cmd == "LOGOUT":
                log_cmd({"cmd": "LOGOUT"})
                send_all(conn, "* BYE Synthetic IMAP4rev1 logging out\r\n")
                send_all(conn, f"{tag} OK LOGOUT completed\r\n")
                break
            else:
                log_cmd({"cmd": cmd, "args": rest})
                send_all(conn, f"{tag} BAD Unsupported command\r\n")
    except Exception:
        pass
    finally:
        try:
            conn.close()
        except Exception:
            pass

srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", port))
srv.listen(32)
print(f"READY {port}", flush=True)

while True:
    try:
        client, _ = srv.accept()
        t = threading.Thread(target=handle_client, args=(client,), daemon=True)
        t.start()
    except Exception:
        break
"#;

fn spawn_synthetic_imap(
    dir: &Path,
    cert_cn: &str,
    plain_tcp: bool,
    initial_state: Value,
) -> SyntheticImapServer {
    let port = free_port();
    let (cert_path, key_path) = generate_self_signed_cert(dir, cert_cn, &format!("imap-{port}"));
    let script_path = dir.join(format!("imap-server-{port}.py"));
    let control_path = dir.join(format!("imap-control-{port}.json"));
    let log_path = dir.join(format!("imap-log-{port}.jsonl"));
    fs::write(&script_path, SYNTHETIC_IMAP_PY).unwrap();
    fs::write(&control_path, serde_json::to_vec(&initial_state).unwrap()).unwrap();
    fs::write(&log_path, "").unwrap();

    let mut child = Command::new("python3")
        .arg(&script_path)
        .arg(port.to_string())
        .arg(&cert_path)
        .arg(&key_path)
        .arg(&control_path)
        .arg(&log_path)
        .arg(if plain_tcp { "plain" } else { "tls" })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let mut ready = false;
    for _ in 0..50 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !ready {
        let _ = child.kill();
        panic!("synthetic IMAP server did not become ready on port {port}");
    }

    SyntheticImapServer {
        child,
        addr: SocketAddr::from(([127, 0, 0, 1], port)),
        ca_cert: cert_path,
        control_path,
        log_path,
    }
}

fn read_imap_logs(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn assert_no_password_leak(text: &str) {
    assert!(
        !text.contains(TEST_APP_PASSWORD),
        "app password leaked in output"
    );
}

async fn request(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    support::http_req_with_bearer(port, method, path, TOKEN, body)
        .await
        .unwrap()
}

async fn execute_imap(
    run: &imap::Run<'_>,
    s: &RunningServer,
    root: &Path,
    who: &ReadPrincipal,
    body: Value,
    enabled: impl Fn() -> bool + Sync,
) -> Result<Value, ReadError> {
    let state = s.state();
    let data = serde_json::to_vec(&body).unwrap();
    let ctx = Batch3Context {
        model_discovery: &state.model_discovery,
        db: state.db.as_ref().unwrap(),
        b2: &state.batch2_state,
        state: &state.batch3_state,
        realtime: &state.batch4_state,
        data_dir: root,
        host_state: &state.host_state,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local-human",
        bearer_token: None,
        install_token: TOKEN,
        version: "0.1.0",
        port: s.port(),
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        body: &data,
    };
    imap::execute(run, &ctx, who, enabled, |v| v).await
}

fn imap_search(connector_id: &str, mailbox: &str, limit: usize, search: &str) -> Value {
    json!({
        "connectorId": connector_id,
        "requestId": "req-imap-list",
        "operation": "mail.list",
        "args": {
            "start": "2026-12-01T00:00:00+09:00",
            "end": "2026-12-31T00:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "mailbox": mailbox,
            "limit": limit,
            "search": search,
            "cursor": null
        }
    })
}

#[tokio::test]
async fn open_port_auth_tls_and_mailbox_failures_never_report_success_or_empty_inbox() {
    assert!(FORBIDDEN_EXACT_ENV_KEYS.contains(&AFDESK_VAULT_KEY_ENV));
    let root = temp_root("imap-failures");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let presets = imap::verified_provider_presets();
    let preset_arr = presets.as_array().unwrap();
    assert!(preset_arr.iter().any(|p| p["provider"] == "naver"
        && p["imapHost"] == "imap.naver.com"
        && p["imapPort"] == 993
        && p["tls"] == "implicit"
        && p["smtpSupported"] == false));

    let base_state = json!({
        "user": TEST_USER,
        "password": TEST_APP_PASSWORD,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "INBOX": { "uid_validity": 1001, "messages": [] }
        }
    });

    let plain_srv = spawn_synthetic_imap(&dir, TEST_HOST, true, base_state.clone());
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), plain_srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), plain_srv.ca_cert.clone());

    let (st, create_body) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-fail-check",
            "kind": "imap_smtp",
            "label": "IMAP Test",
            "configNonsecret": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "mailbox": "INBOX" },
            "secrets": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "INBOX" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_no_password_leak(&create_body.to_string());

    let (st, test_plain) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_plain["ok"], false);
    assert_eq!(test_plain["failedStage"], "tls_handshake");
    assert_no_password_leak(&test_plain.to_string());

    let (st, sync_plain) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(sync_plain["error"]["code"], "imap_tls_failed");
    assert_no_password_leak(&sync_plain.to_string());

    let wrong_host_srv =
        spawn_synthetic_imap(&dir, "wrong.example.test", false, base_state.clone());
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), wrong_host_srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), wrong_host_srv.ca_cert.clone());

    let (st, test_wrong_host) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_wrong_host["ok"], false);
    assert_eq!(test_wrong_host["failedStage"], "tls_handshake");
    assert_no_password_leak(&test_wrong_host.to_string());

    let tls_srv = spawn_synthetic_imap(&dir, TEST_HOST, false, base_state.clone());
    let (other_ca, _) = generate_self_signed_cert(&dir, "other-ca.example.test", "other-ca");
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), tls_srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), other_ca);

    let (st, test_untrusted) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_untrusted["ok"], false);
    assert_eq!(test_untrusted["failedStage"], "tls_handshake");

    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), tls_srv.ca_cert.clone());
    let mut auth_reject = base_state.clone();
    auth_reject["reject_auth"] = json!(true);
    fs::write(
        &tls_srv.control_path,
        serde_json::to_vec(&auth_reject).unwrap(),
    )
    .unwrap();

    let (st, test_auth) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_auth["ok"], false);
    assert_eq!(test_auth["failedStage"], "authentication");
    assert_no_password_leak(&test_auth.to_string());

    let (st, sync_auth) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(sync_auth["error"]["code"], "imap_auth_failed");
    assert_no_password_leak(&sync_auth.to_string());

    let mut select_reject = base_state.clone();
    select_reject["reject_select"] = json!(true);
    fs::write(
        &tls_srv.control_path,
        serde_json::to_vec(&select_reject).unwrap(),
    )
    .unwrap();

    let (st, test_select) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(test_select["ok"], false);
    assert_eq!(test_select["failedStage"], "mailbox_select");

    let (st, sync_select) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-fail-check/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(sync_select["error"]["code"], "imap_mailbox_select_failed");

    let (st, ssrf_create) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-ssrf",
            "kind": "imap_smtp",
            "label": "IMAP SSRF",
            "secrets": { "imapHost": "127.0.0.1", "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_no_password_leak(&ssrf_create.to_string());

    let (st, ssrf_test) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-ssrf/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(ssrf_test["error"]["code"], "ssrf_blocked");

    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let rec = db
        .get_connector_runtime_record("imap-fail-check")
        .unwrap()
        .unwrap();
    assert_eq!(rec.state, "error");
    assert_no_password_leak(&rec.last_error.unwrap_or_default());
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn empty_mailbox_korean_subjects_multipart_body_pagination_uidvalidity_and_reconnect() {
    let root = temp_root("imap-read-flow");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let empty_state = json!({
        "user": TEST_USER,
        "password": TEST_APP_PASSWORD,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "INBOX": { "uid_validity": 1001, "messages": [] }
        }
    });
    let srv = spawn_synthetic_imap(&dir, TEST_HOST, false, empty_state);
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), srv.ca_cert.clone());

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-main",
            "kind": "imap_smtp",
            "label": "Naver IMAP",
            "configNonsecret": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "mailbox": "INBOX" },
            "secrets": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "INBOX" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, tested) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-main/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tested["ok"], true);
    assert_eq!(tested["stages"]["tcpConnect"], true);
    assert_eq!(tested["stages"]["tlsAuth"], true);
    assert_eq!(tested["stages"]["mailboxSelect"], true);
    assert_eq!(tested["uidValidity"], 1001);

    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let conn_id = db
        .link_verified_personal_account(&owner.account, "imap-main", TEST_USER)
        .unwrap();
    db.create_bot(&json!({
        "botId": "bot-imap",
        "slug": "bot-imap",
        "displayName": "IMAP Bot",
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .unwrap();
    let who = ReadPrincipal {
        owner: owner.account.clone(),
        device: "local".into(),
        bot: "bot-imap".into(),
        context: ReadContext::Direct("private-imap".into()),
    };
    db.set_personal_read_permission(&conn_id, &who, "mail.list", true)
        .unwrap();
    assert!(
        db.with_personal_read(&conn_id, &who, "mail.read", None, |_| ())
            .is_err()
    );
    db.set_personal_read_permission(&conn_id, &who, "mail.read", true)
        .unwrap();

    let state = s.state();
    let run = imap::Run::new(&state.batch3_state);

    let empty_res = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        imap_search(&conn_id, "INBOX", 2, ""),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(empty_res["status"], "ok");
    assert_eq!(empty_res["missing"], 0);
    assert_eq!(empty_res["items"].as_array().unwrap().len(), 0);
    assert!(empty_res["nextCursor"].is_null());

    let multipart_body = concat!(
        "From: \"=?UTF-8?B?6rmA7LKg7IiY?=\" <kim@example.test>\r\n",
        "Subject: =?UTF-8?B?7KO86rCEIO2ajOydmCDslYjrgrQ=?=\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"mix-bnd\"\r\n",
        "\r\n",
        "--mix-bnd\r\n",
        "Content-Type: multipart/alternative; boundary=\"alt-bnd\"\r\n",
        "\r\n",
        "--alt-bnd\r\n",
        "Content-Type: text/plain; charset=UTF-8\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "7JWI64WV7ZWY7IS47JqULiDspJHsmpQg67O466y4IOuCtOyaqeyeheuLiOuLpC4=\r\n",
        "--alt-bnd\r\n",
        "Content-Type: text/html; charset=UTF-8\r\n",
        "\r\n",
        "<html><body><img src=\"https://tracker.example.test/px.png\">HTML_ONLY</body></html>\r\n",
        "--alt-bnd--\r\n",
        "--mix-bnd\r\n",
        "Content-Type: application/pdf; name=\"secret.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"secret.pdf\"\r\n",
        "\r\n",
        "ATTACHMENT_SHOULD_NOT_APPEAR\r\n",
        "--mix-bnd--\r\n"
    );

    let big_plain = format!(
        "From: big@example.test\r\nSubject: Oversized\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\n{}",
        "A".repeat(6000)
    );

    let populated = json!({
        "user": TEST_USER,
        "password": TEST_APP_PASSWORD,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "INBOX": {
                "uid_validity": 1001,
                "messages": [
                    {
                        "uid": 101,
                        "internal_date": "10-Dec-2026 09:00:00 +0900",
                        "headers": "From: alpha@example.test\r\nSubject: =?UTF-8?Q?=EC=9D=BC=EC=A0=95_=ED=99=95=EC=9D=B8?=\r\nDate: Thu, 10 Dec 2026 09:00:00 +0900\r\n\r\n",
                        "raw_body": "From: alpha@example.test\r\nSubject: First\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nFirst body"
                    },
                    {
                        "uid": 102,
                        "internal_date": "11-Dec-2026 10:00:00 +0900",
                        "headers": "From: beta@example.test\r\nSubject: 프로젝트 알림\r\nDate: Fri, 11 Dec 2026 10:00:00 +0900\r\n\r\n",
                        "raw_body": "From: beta@example.test\r\nSubject: Second\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nSecond body"
                    },
                    {
                        "uid": 103,
                        "internal_date": "12-Dec-2026 11:00:00 +0900",
                        "headers": "From: gamma@example.test\r\nSubject: Oversized\r\nDate: Sat, 12 Dec 2026 11:00:00 +0900\r\n\r\n",
                        "raw_body": big_plain
                    },
                    {
                        "uid": 104,
                        "internal_date": "13-Dec-2026 12:00:00 +0900",
                        "headers": "From: delta@example.test\r\nSubject: Delta Notice\r\nDate: Sun, 13 Dec 2026 12:00:00 +0900\r\n\r\n",
                        "raw_body": "From: delta@example.test\r\nSubject: Delta Notice\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nDelta body"
                    },
                    {
                        "uid": 105,
                        "internal_date": "14-Dec-2026 13:00:00 +0900",
                        "headers": "From: =?UTF-8?B?6rmA7LKg7IiY?= <kim@example.test>\r\nSubject: =?UTF-8?B?7KO86rCEIO2ajOydmCDslYjrgrQ=?=\r\nDate: Mon, 14 Dec 2026 13:00:00 +0900\r\n\r\n",
                        "raw_body": multipart_body
                    }
                ]
            }
        }
    });
    fs::write(&srv.control_path, serde_json::to_vec(&populated).unwrap()).unwrap();

    let p1 = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        imap_search(&conn_id, "INBOX", 2, ""),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(p1["status"], "ok");
    assert_eq!(p1["uidValidity"], 1001);
    let p1_items = p1["items"].as_array().unwrap();
    assert_eq!(p1_items.len(), 2);
    assert_eq!(p1_items[0]["uid"], 105);
    assert_eq!(p1_items[0]["subject"], "주간 회의 안내");
    assert_eq!(p1_items[0]["sender"], "김철수 <kim@example.test>");
    assert_eq!(p1_items[1]["uid"], 104);
    assert!(p1["nextCursor"].as_str().is_some());

    let mut q2 = imap_search(&conn_id, "INBOX", 2, "");
    q2["args"]["cursor"] = p1["nextCursor"].clone();
    let p2 = execute_imap(&run, &s, &dir, &who, q2.clone(), || true)
        .await
        .unwrap();
    assert_eq!(
        execute_imap(&run, &s, &dir, &who, q2, || true).await,
        Err(ReadError::Changed)
    );
    let p2_items = p2["items"].as_array().unwrap();
    assert_eq!(p2_items.len(), 2);
    assert_eq!(p2_items[0]["uid"], 103);
    assert_eq!(p2_items[1]["uid"], 102);
    assert_eq!(p2_items[1]["subject"], "프로젝트 알림");

    let mut q3 = imap_search(&conn_id, "INBOX", 2, "");
    q3["args"]["cursor"] = p2["nextCursor"].clone();
    let p3 = execute_imap(&run, &s, &dir, &who, q3, || true)
        .await
        .unwrap();
    let p3_items = p3["items"].as_array().unwrap();
    assert_eq!(p3_items.len(), 1);
    assert_eq!(p3_items[0]["uid"], 101);
    assert_eq!(p3_items[0]["subject"], "일정 확인");
    assert!(p3["nextCursor"].is_null());

    let mut all_uids = Vec::new();
    for item in p1_items
        .iter()
        .chain(p2_items.iter())
        .chain(p3_items.iter())
    {
        all_uids.push(item["uid"].as_u64().unwrap());
    }
    assert_eq!(all_uids, vec![105, 104, 103, 102, 101]);

    let body_res = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        json!({
            "connectorId": conn_id,
            "requestId": "req-read-105",
            "operation": "mail.read",
            "args": {
                "source": p1["source"],
                "messageRef": p1_items[0]["messageRef"]
            }
        }),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(body_res["status"], "ok");
    let body_item = &body_res["items"][0];
    assert_eq!(body_item["text"], "안녕하세요. 중요 본문 내용입니다.");
    assert_eq!(body_item["truncated"], false);
    assert_eq!(body_item["remoteImagesBlocked"], true);
    assert_eq!(body_item["attachmentsBlocked"], true);
    assert!(!body_res.to_string().contains("tracker.example.test"));
    assert!(
        !body_res
            .to_string()
            .contains("ATTACHMENT_SHOULD_NOT_APPEAR")
    );
    assert!(!body_res.to_string().contains("HTML_ONLY"));

    let big_res = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        json!({
            "connectorId": conn_id,
            "requestId": "req-read-103",
            "operation": "mail.read",
            "args": {
                "source": p2["source"],
                "messageRef": p2_items[0]["messageRef"]
            }
        }),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(big_res["items"][0]["truncated"], true);
    assert_eq!(
        big_res["items"][0]["text"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        4096
    );

    let p_before_bump = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        imap_search(&conn_id, "INBOX", 2, ""),
        || true,
    )
    .await
    .unwrap();

    let mut bumped = populated.clone();
    bumped["mailboxes"]["INBOX"]["uid_validity"] = json!(2002);
    fs::write(&srv.control_path, serde_json::to_vec(&bumped).unwrap()).unwrap();

    let mut stale_cursor_req = imap_search(&conn_id, "INBOX", 2, "");
    stale_cursor_req["args"]["cursor"] = p_before_bump["nextCursor"].clone();
    assert_eq!(
        execute_imap(&run, &s, &dir, &who, stale_cursor_req, || true).await,
        Err(ReadError::Changed)
    );
    assert_eq!(
        execute_imap(
            &run,
            &s,
            &dir,
            &who,
            json!({
                "connectorId": conn_id,
                "requestId": "req-stale-read",
                "operation": "mail.read",
                "args": {
                    "source": p_before_bump["source"],
                    "messageRef": p_before_bump["items"][0]["messageRef"]
                }
            }),
            || true,
        )
        .await,
        Err(ReadError::Changed)
    );

    let reconnected = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        imap_search(&conn_id, "INBOX", 2, ""),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(reconnected["status"], "ok");
    assert_eq!(reconnected["uidValidity"], 2002);
    assert_eq!(reconnected["items"].as_array().unwrap().len(), 2);

    let logs = read_imap_logs(&srv.log_path);
    assert!(logs.iter().any(|l| l["cmd"] == "EXAMINE"));
    assert!(logs.iter().all(|l| l["cmd"] != "SELECT"));
    assert!(logs.iter().all(|l| l["cmd"] != "STORE"));
    assert!(logs.iter().all(|l| l["cmd"] != "SEEN_MUTATION"));
    assert!(
        logs.iter()
            .all(|l| !l.to_string().contains(TEST_APP_PASSWORD))
    );
    assert!(logs.iter().any(|l| {
        l["cmd"] == "UID"
            && l["args"]
                .as_str()
                .is_some_and(|a| a.starts_with("SEARCH SINCE ") && a.contains(" BEFORE "))
    }));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn interactive_prefix_credentials_and_unsupported_charset_fail_closed() {
    let root = temp_root("imap-b1-m3");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let tricky_user = "kim@example.test";
    let tricky_pass = "QSecret-kR-99887766";
    let tricky_box = "Kbox";

    let state_json = json!({
        "user": tricky_user,
        "password": tricky_pass,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "Kbox": {
                "uid_validity": 7007,
                "messages": [
                    {
                        "uid": 51,
                        "internal_date": "15-Dec-2026 09:00:00 +0900",
                        "headers": "From: legacy@example.test\r\nSubject: Legacy EUC-KR\r\nDate: Tue, 15 Dec 2026 09:00:00 +0900\r\n\r\n",
                        "raw_body": "From: legacy@example.test\r\nSubject: Legacy EUC-KR\r\nContent-Type: text/plain; charset=euc-kr\r\n\r\nLegacy body"
                    }
                ]
            }
        }
    });
    let srv = spawn_synthetic_imap(&dir, TEST_HOST, false, state_json);
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), srv.ca_cert.clone());

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-tricky",
            "kind": "imap_smtp",
            "label": "Kim Mail",
            "secrets": {
                "imapHost": TEST_HOST,
                "imapPort": 993,
                "username": tricky_user,
                "password": tricky_pass,
                "mailbox": tricky_box
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, tested) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-tricky/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tested["ok"], true);
    assert_eq!(tested["mailbox"], tricky_box);
    assert!(!tested.to_string().contains(tricky_pass));

    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let conn_id = db
        .link_verified_personal_account(&owner.account, "imap-tricky", tricky_user)
        .unwrap();
    db.create_bot(&json!({
        "botId": "bot-tricky",
        "slug": "bot-tricky",
        "displayName": "Tricky Bot",
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .unwrap();
    let who = ReadPrincipal {
        owner: owner.account.clone(),
        device: "local".into(),
        bot: "bot-tricky".into(),
        context: ReadContext::Direct("conv-tricky".into()),
    };
    db.set_personal_read_permission(&conn_id, &who, "mail.list", true)
        .unwrap();
    db.set_personal_read_permission(&conn_id, &who, "mail.read", true)
        .unwrap();

    let state = s.state();
    let run = imap::Run::new(&state.batch3_state);
    let list_res = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        imap_search(&conn_id, tricky_box, 5, ""),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(list_res["items"].as_array().unwrap().len(), 1);

    let read_res = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        json!({
            "connectorId": conn_id,
            "requestId": "req-euckr-read",
            "operation": "mail.read",
            "args": {
                "source": list_res["source"],
                "messageRef": list_res["items"][0]["messageRef"]
            }
        }),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(read_res["status"], "partial");
    assert_eq!(read_res["missing"], 1);
    assert_eq!(read_res["items"].as_array().unwrap().len(), 0);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn disconnect_invalidates_refs_deletes_vault_secret_and_returns_revocation_guidance() {
    let root = temp_root("imap-disconnect");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let state_json = json!({
        "user": TEST_USER,
        "password": TEST_APP_PASSWORD,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "INBOX": {
                "uid_validity": 3003,
                "messages": [
                    {
                        "uid": 10,
                        "internal_date": "15-Dec-2026 09:00:00 +0900",
                        "headers": "From: sender@example.test\r\nSubject: =?UTF-8?B?64Sk7J2067KEIOuplOydvA==?=\r\nDate: Tue, 15 Dec 2026 09:00:00 +0900\r\n\r\n",
                        "raw_body": "From: sender@example.test\r\nSubject: Naver\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nMail content"
                    },
                    {
                        "uid": 11,
                        "internal_date": "16-Dec-2026 09:00:00 +0900",
                        "headers": "From: sender2@example.test\r\nSubject: Second Mail\r\nDate: Wed, 16 Dec 2026 09:00:00 +0900\r\n\r\n",
                        "raw_body": "From: sender2@example.test\r\nSubject: Second Mail\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nSecond content"
                    }
                ]
            }
        }
    });

    let naver_host = "imap.naver.com";
    let srv = spawn_synthetic_imap(&dir, naver_host, false, state_json);
    s.set_connector_egress_override(format!("{naver_host}:993"), srv.addr);
    s.set_imap_test_ca_file(format!("{naver_host}:993"), srv.ca_cert.clone());

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-naver",
            "kind": "imap_smtp",
            "label": "Naver Mail",
            "configNonsecret": { "imapHost": naver_host, "imapPort": 993, "username": TEST_USER, "mailbox": "INBOX" },
            "secrets": { "imapHost": naver_host, "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "INBOX" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, tested) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-naver/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tested["ok"], true);

    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let conn_id = db
        .link_verified_personal_account(&owner.account, "imap-naver", TEST_USER)
        .unwrap();
    db.create_bot(&json!({
        "botId": "bot-naver",
        "slug": "bot-naver",
        "displayName": "Naver Bot",
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .unwrap();
    let who = ReadPrincipal {
        owner: owner.account.clone(),
        device: "local".into(),
        bot: "bot-naver".into(),
        context: ReadContext::Direct("conv-naver".into()),
    };
    db.set_personal_read_permission(&conn_id, &who, "mail.list", true)
        .unwrap();
    db.set_personal_read_permission(&conn_id, &who, "mail.read", true)
        .unwrap();

    let state = s.state();
    let run = imap::Run::new(&state.batch3_state);
    let page = execute_imap(
        &run,
        &s,
        &dir,
        &who,
        imap_search(&conn_id, "INBOX", 1, ""),
        || true,
    )
    .await
    .unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert!(page["nextCursor"].as_str().is_some());
    assert_no_password_leak(&page.to_string());

    let (st, revoke_body) = request(
        s.port(),
        Method::DELETE,
        &format!("/api/personal-connections/revoke/{conn_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(revoke_body["revoked"], true);
    assert_eq!(revoke_body["providerRevoked"], false);
    assert_eq!(
        revoke_body["appPasswordRevocationGuidance"]["provider"],
        "naver"
    );
    assert!(
        !revoke_body["appPasswordRevocationGuidance"]["steps"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_no_password_leak(&revoke_body.to_string());

    let vault = s.batch3_state().vault().unwrap();
    assert!(
        af_desk_server::routes_batch3::connectors_runtime::load_connector_secrets(
            &vault,
            "imap-naver"
        )
        .is_none()
    );

    let mut next_after_revoke = imap_search(&conn_id, "INBOX", 1, "");
    next_after_revoke["args"]["cursor"] = page["nextCursor"].clone();
    assert_eq!(
        execute_imap(&run, &s, &dir, &who, next_after_revoke, || true).await,
        Err(ReadError::NotFound)
    );
    assert_eq!(
        execute_imap(
            &run,
            &s,
            &dir,
            &who,
            json!({
                "connectorId": conn_id,
                "requestId": "req-read-after-revoke",
                "operation": "mail.read",
                "args": {
                    "source": page["source"],
                    "messageRef": page["items"][0]["messageRef"]
                }
            }),
            || true,
        )
        .await,
        Err(ReadError::NotFound)
    );
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn chat_route_and_connector_sync_imap_end_to_end() {
    let root = temp_root("imap-chat-sync");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let state_json = json!({
        "user": TEST_USER,
        "password": TEST_APP_PASSWORD,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "Work": {
                "uid_validity": 4004,
                "messages": [
                    {
                        "uid": 21,
                        "internal_date": "15-Dec-2026 09:30:00 +0900",
                        "headers": "From: lead@example.test\r\nSubject: =?UTF-8?B?7KO86rCEIO2ajOydmCDslYjrgrQ=?=\r\nDate: Tue, 15 Dec 2026 09:30:00 +0900\r\n\r\n",
                        "raw_body": "From: lead@example.test\r\nSubject: =?UTF-8?B?7KO86rCEIO2ajOydmCDslYjrgrQ=?=\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\n회의는 오전 10시입니다."
                    }
                ]
            }
        }
    });
    let srv = spawn_synthetic_imap(&dir, TEST_HOST, false, state_json.clone());
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), srv.ca_cert.clone());

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-work",
            "kind": "imap_smtp",
            "label": "Work Mail",
            "secrets": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "Work" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, sync1) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-work/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sync1["ok"], true);
    assert_eq!(sync1["fetchedCount"], 1);
    assert_eq!(sync1["mailbox"], "Work");
    assert_eq!(sync1["uidValidity"], 4004);
    assert_eq!(sync1["cursorReset"], false);

    let (st, sync2) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-work/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sync2["fetchedCount"], 0);
    assert_eq!(sync2["cursorReset"], false);

    let mut bumped = state_json;
    bumped["mailboxes"]["Work"]["uid_validity"] = json!(5005);
    fs::write(&srv.control_path, serde_json::to_vec(&bumped).unwrap()).unwrap();

    let (st, sync3) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-work/sync",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sync3["uidValidity"], 5005);
    assert_eq!(sync3["cursorReset"], true);
    assert_eq!(sync3["fetchedCount"], 1);

    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let conn_id = db
        .link_verified_personal_account(&owner.account, "imap-work", TEST_USER)
        .unwrap();
    db.create_bot(&json!({
        "botId": "bot-chat-imap",
        "slug": "bot-chat-imap",
        "displayName": "Chat IMAP Bot",
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .unwrap();
    let conv_id = "conv-bot-chat-imap";

    let (st, _) = request(
        s.port(),
        Method::PUT,
        "/api/personal-connections/chat-permission",
        Some(json!({
            "botId": "bot-chat-imap",
            "connectorId": conn_id,
            "conversationId": conv_id,
            "operation": "mail.list",
            "allow": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, list_chat) = request(
        s.port(),
        Method::POST,
        "/api/bots/bot-chat-imap/messages",
        Some(json!({
            "conversationId": conv_id,
            "content": "최근 메일 목록 보여줘",
            "personalRead": {
                "connectorId": conn_id,
                "operation": "mail.list",
                "requestId": "req-chat-list-1",
                "args": {
                    "start": "2026-12-01T00:00:00+09:00",
                    "end": "2026-12-31T00:00:00+09:00",
                    "timeZone": "Asia/Seoul",
                    "mailbox": "Work",
                    "limit": 5,
                    "search": "",
                    "cursor": null
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list_chat["result"]["items"][0]["subject"], "주간 회의 안내");
    assert_no_password_leak(&list_chat.to_string());

    let (st, _) = request(
        s.port(),
        Method::PUT,
        "/api/personal-connections/chat-permission",
        Some(json!({
            "botId": "bot-chat-imap",
            "connectorId": conn_id,
            "conversationId": conv_id,
            "operation": "mail.read",
            "allow": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, read_chat) = request(
        s.port(),
        Method::POST,
        "/api/bots/bot-chat-imap/messages",
        Some(json!({
            "conversationId": conv_id,
            "content": "이 메일 본문 읽어줘",
            "personalRead": {
                "connectorId": conn_id,
                "operation": "mail.read",
                "requestId": "req-chat-read-1",
                "args": {
                    "search": {
                        "start": "2026-12-01T00:00:00+09:00",
                        "end": "2026-12-31T00:00:00+09:00",
                        "timeZone": "Asia/Seoul",
                        "mailbox": "Work",
                        "limit": 5,
                        "search": "",
                        "cursor": null
                    },
                    "target": {
                        "sender": list_chat["result"]["items"][0]["sender"],
                        "subject": list_chat["result"]["items"][0]["subject"],
                        "receivedAt": list_chat["result"]["items"][0]["receivedAt"]
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        read_chat["result"]["items"][0]["text"],
        "회의는 오전 10시입니다."
    );
    assert_no_password_leak(&read_chat.to_string());

    let logs = read_imap_logs(&srv.log_path);
    assert!(logs.iter().all(|l| l["cmd"] != "SELECT"));
    assert!(logs.iter().all(|l| l["cmd"] != "STORE"));
    assert!(logs.iter().all(|l| l["cmd"] != "SEEN_MUTATION"));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn imap_link_verifies_credentials_enforces_gates_and_reports_management_status() {
    let root = temp_root("imap-link-flow");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let imap_state = json!({
        "user": TEST_USER,
        "password": TEST_APP_PASSWORD,
        "reject_auth": false,
        "reject_select": false,
        "mailboxes": {
            "INBOX": { "uid_validity": 2002, "messages": [] }
        }
    });
    let srv = spawn_synthetic_imap(&dir, TEST_HOST, false, imap_state);
    s.set_connector_egress_override(format!("{TEST_HOST}:993"), srv.addr);
    s.set_imap_test_ca_file(format!("{TEST_HOST}:993"), srv.ca_cert.clone());

    assert!(!af_desk_server::personal_connections::reject_path(
        &Method::POST,
        "/api/personal-connections/imap-link",
        "/api/personal-connections/imap-link",
    ));

    let (st, bad_body) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "bad/id" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_body}");

    let (st, bad_query) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link?x=1",
        Some(json!({ "connectorId": "imap-link-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_query}");

    let (st, missing) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-missing" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing}");

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-link-1",
            "kind": "imap_smtp",
            "label": "IMAP Link Test",
            "configNonsecret": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "mailbox": "INBOX" },
            "secrets": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "INBOX" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, unconnected) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unconnected}");

    let (st, tested) = request(
        s.port(),
        Method::POST,
        "/api/connectors/imap-link-1/test",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tested}");
    assert_eq!(tested["ok"], true, "{tested}");

    let (st, bad_pass_create) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-link-bad",
            "kind": "imap_smtp",
            "label": "IMAP Bad Pass",
            "configNonsecret": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "mailbox": "INBOX" },
            "secrets": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "password": "wrong-app-password", "mailbox": "INBOX" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bad_pass_create}");

    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    db.update_connector_runtime(
        "imap-link-bad",
        &af_desk_db::ConnectorRuntimePatch {
            state: Some("connected".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let (st, rejected) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-bad" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "reauth_required");
    assert_no_password_leak(&rejected.to_string());

    let (st, linked) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{linked}");
    assert_eq!(linked["authMode"], "app_password");
    assert!(
        linked["connectionId"]
            .as_str()
            .is_some_and(|v| !v.is_empty()),
        "{linked}"
    );
    assert_no_password_leak(&linked.to_string());

    let (st, mgmt) = request(
        s.port(),
        Method::GET,
        "/api/personal-connections/management",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{mgmt}");
    assert_no_password_leak(&mgmt.to_string());
    let conn_id = linked["connectionId"].as_str().unwrap();
    let found = mgmt["connections"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["connectionId"] == conn_id))
        .expect("linked imap connection in management");
    assert_eq!(found["kind"], "imap_smtp");
    assert_eq!(found["authMode"], "app_password");
    assert_eq!(found["status"], "connected");

    db.create_bot(&json!({
        "botId": "bot-imap-mgmt",
        "slug": "bot-imap-mgmt",
        "displayName": "IMAP Mgmt Bot",
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let who = ReadPrincipal {
        owner: owner.account.clone(),
        device: af_desk_db::personal_connections::chat::DEVICE.into(),
        bot: "bot-imap-mgmt".into(),
        context: ReadContext::Direct("conv-imap-mgmt".into()),
    };
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (bot_id, conversation_id, created_at, updated_at) VALUES ('bot-imap-mgmt', 'conv-imap-mgmt', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.set_personal_read_permission(conn_id, &who, "mail.list", true)
        .unwrap();
    let (st, mgmt_after_grant) = request(
        s.port(),
        Method::GET,
        "/api/personal-connections/management",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{mgmt_after_grant}");
    let granted = mgmt_after_grant["connections"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["connectionId"] == conn_id))
        .expect("granted imap connection in management");
    assert_eq!(granted["status"], "readable", "{granted}");
    assert_eq!(granted["grants"][0]["valid"], true, "{granted}");

    let (st, relink) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{relink}");
    assert_eq!(relink["error"]["code"], "already_linked");

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-link-private",
            "kind": "imap_smtp",
            "label": "IMAP Private Host",
            "configNonsecret": { "imapHost": "127.0.0.1", "imapPort": 993, "username": TEST_USER, "mailbox": "INBOX" },
            "secrets": { "imapHost": "127.0.0.1", "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "INBOX" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    db.update_connector_runtime(
        "imap-link-private",
        &af_desk_db::ConnectorRuntimePatch {
            state: Some("connected".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let (st, ssrf_res) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-private" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ssrf_res}");
    assert_eq!(ssrf_res["error"]["code"], "ssrf_blocked");

    let (st, _) = request(
        s.port(),
        Method::POST,
        "/api/connectors",
        Some(json!({
            "id": "imap-link-badbox",
            "kind": "imap_smtp",
            "label": "IMAP Bad Box",
            "configNonsecret": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "mailbox": "Bad\r\nBox" },
            "secrets": { "imapHost": TEST_HOST, "imapPort": 993, "username": TEST_USER, "password": TEST_APP_PASSWORD, "mailbox": "Bad\r\nBox" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    db.update_connector_runtime(
        "imap-link-badbox",
        &af_desk_db::ConnectorRuntimePatch {
            state: Some("connected".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let (st, badbox_res) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-badbox" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{badbox_res}");
    assert_eq!(badbox_res["error"]["code"], "invalid_imap_config");

    let snap = db
        .imap_link_snapshot("imap-link-1")
        .unwrap()
        .expect("imap snapshot");
    db.set_estop(true).unwrap();
    db.set_estop(false).unwrap();
    let epoch_err = db
        .link_verified_imap_account(
            &owner.account,
            "imap-link-1",
            "other@example.com",
            &af_desk_db::personal_connections::ImapLinkCheck {
                expected_estop_epoch: snap.estop_epoch,
                expected_config_json: &snap.config_json,
                expected_vault_ref: snap.vault_ref.as_deref(),
                expected_updated_at: snap.updated_at,
            },
        )
        .expect_err("estop epoch bump must reject imap link");
    assert!(
        matches!(
            epoch_err,
            af_desk_db::DbError::Conflict {
                code: "permission_changed",
                ..
            }
        ),
        "{epoch_err:?}"
    );

    let state = s.state();
    let link_body = serde_json::to_vec(&json!({ "connectorId": "imap-link-1" })).unwrap();
    let remote_ctx = Batch3Context {
        model_discovery: &state.model_discovery,
        db: state.db.as_ref().unwrap(),
        b2: &state.batch2_state,
        state: &state.batch3_state,
        realtime: &state.batch4_state,
        data_dir: &dir,
        host_state: &state.host_state,
        ingress_mode: &af_desk_server::auth::IngressMode::TailscaleServe {
            host: "example.ts.net".to_string(),
        },
        actor: "mobile:standard",
        bearer_token: None,
        install_token: TOKEN,
        version: "0.1.0",
        port: s.port(),
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        body: &link_body,
    };
    let remote_resp = imap::link_connector(&remote_ctx).await;
    assert_eq!(remote_resp.status(), StatusCode::FORBIDDEN);

    let boot_hold_state = af_desk_server::routes_wave0::HostRuntimeState::new(
        af_desk_server::config::HostMode::BootHold,
    );
    let hold_ctx = Batch3Context {
        host_state: &boot_hold_state,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local-human",
        ..remote_ctx
    };
    let hold_resp = imap::link_connector(&hold_ctx).await;
    assert_eq!(hold_resp.status(), StatusCode::CONFLICT);

    db.set_estop(true).unwrap();
    let (st, estop_blocked) = request(
        s.port(),
        Method::POST,
        "/api/personal-connections/imap-link",
        Some(json!({ "connectorId": "imap-link-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{estop_blocked}");
    assert_eq!(estop_blocked["error"]["code"], "estop_active");

    let _ = fs::remove_dir_all(&root);
}
