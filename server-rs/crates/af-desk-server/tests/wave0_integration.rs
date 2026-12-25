#![forbid(unsafe_code)]

#[cfg(unix)]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::header::{
    ACCEPT, AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, REFERER,
    SET_COOKIE,
};
use http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify, oneshot};

use af_desk_server::auth::{
    decode_hono_path, encode_uri_component, is_loopback_ip, resolve_pathname, strip_query_param,
    try_decode_uri_component, ui_content_security_policy,
};
use af_desk_server::boot_hold::is_boot_hold_blocked_start_path;
use af_desk_server::config::{
    Config, ConfigError, HostMode, UserHomeResolution, parse_dscl_nfs_home, parse_env_bool_flag,
    parse_passwd_home_for_uid, paths_refer_to_same_dir, resolve_host_mode_file_path,
    resolve_lock_home, resolve_lock_home_for_mode, resolve_lock_home_with_home_resolution,
    resolve_os_home_without_env, resolve_startup_host_mode, suffixes_equal_with_case_fold,
};
use af_desk_server::http1::MAX_HEADER_BYTES;
use af_desk_server::lock::{DeskServerLock, LockError, interpret_kill_probe};
use af_desk_server::proxy::{
    UpstreamTarget, WsUpgradeOpts, forward_websocket_upgrade, rewrite_csp_host,
    rewrite_host_for_upstream, translate_cookie_header_bytes,
};
#[cfg(unix)]
use af_desk_server::routes_wave0::command_resume_handler_with_budgets;
use af_desk_server::routes_wave0::{HostResumeResponse, ResumeHandler};
use af_desk_server::server::{
    MAX_CONCURRENT_CONNECTIONS, ServerState, dispatch_accepted_stream, handle_connection,
    serve_with_shutdown_limit, spawn_server,
};
use af_desk_server::shadow_log::{redact_headers, redact_uri_path};

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn test_config(port: u16, host_mode: HostMode) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-test".to_string(),
        host_mode,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-wave0".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: temp_path("srv-lock", "dir"),
        data_dir: None,
        web_dir: None,
        migrations_dir: None,
    }
}

fn run_command_with_timeout(cmd: &mut Command, timeout: Duration) -> std::process::Output {
    use std::io::Read;

    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn command");
    let mut stdout = child.stdout.take().expect("capture stdout");
    let mut stderr = child.stderr.take().expect("capture stderr");
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll child status") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("timed out waiting for command after {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout_bytes = out_thread.join().unwrap_or_default();
    let stderr_bytes = err_thread.join().unwrap_or_default();
    std::process::Output {
        status,
        stdout: stdout_bytes,
        stderr: stderr_bytes,
    }
}

struct HttpReply {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

async fn send_http(
    port: u16,
    method: Method,
    path_and_query: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> HttpReply {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect to server");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder().method(method).uri(path_and_query);
    let mut has_host = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        builder = builder.header(*name, *value);
    }
    if !has_host {
        builder = builder.header(HOST, format!("127.0.0.1:{port}"));
    }

    let payload = body.map(|b| Bytes::from(b.to_vec())).unwrap_or_default();
    let req = builder.body(Full::new(payload)).expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status().as_u16();
    let resp_headers = res.headers().clone();
    let collected = res
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    HttpReply {
        status,
        headers: resp_headers,
        body: collected.to_vec(),
    }
}

async fn send_raw_http(port: u16, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw");
    let _ = stream.write_all(raw).await;
    let _ = stream.flush().await;
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

fn is_single_http_response_complete(bytes: &[u8]) -> bool {
    let Some(header_end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&bytes[..header_end]);
    let mut content_length = None;
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("transfer-encoding") {
                return false;
            }
            if trimmed_name.eq_ignore_ascii_case("content-length")
                && let Ok(expected) = value.trim().parse::<usize>()
            {
                content_length = Some(expected);
            }
        }
    }
    match content_length {
        Some(expected) => bytes.len() - (header_end + 4) >= expected,
        None => false,
    }
}

async fn send_raw_http_single(port: u16, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw");
    let _ = stream.write_all(raw).await;
    let _ = stream.flush().await;
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    out.extend_from_slice(&buf[..n]);
                    if is_single_http_response_complete(&out) {
                        break;
                    }
                }
            }
        }
    })
    .await;
    String::from_utf8_lossy(&out).into_owned()
}

fn temp_path(tag: &str, ext: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "af-desk-server-{tag}-{}-{nanos}-{seq}.{ext}",
        std::process::id()
    ))
}

fn write_token_file(path: &Path, content: &str) {
    std::fs::write(path, content).expect("write token file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[test]
fn path_resolution_and_hono_decoding_match_ts() {
    assert_eq!(resolve_pathname("/api/sessions//."), "/api/sessions//");
    assert_eq!(resolve_pathname("/api/a//.."), "/api/a/");
    assert_eq!(resolve_pathname("/api/x/../stt"), "/api/stt");
    assert_eq!(resolve_pathname("/api/a/%2e%2e/b"), "/api/b");
    assert_eq!(resolve_pathname("/api/a/%252e/b"), "/api/a/%252e/b");
    assert_eq!(decode_hono_path("/api/a/%252e/b"), "/api/a/%252e/b");
    assert_eq!(
        decode_hono_path("/api/sessions%2Ffork"),
        "/api/sessions%2Ffork"
    );
    assert_eq!(decode_hono_path("/api/%73essions"), "/api/sessions");
    assert_eq!(
        decode_hono_path("/api/%e0%a4%a/%73essions"),
        "/api/%e0%a4%a/sessions"
    );
    assert_eq!(
        decode_hono_path("/api/a%e0%a4%a-%73essions"),
        "/api/a%e0%a4%a-sessions"
    );
    assert_eq!(decode_hono_path("/api/%e0%a4%80/%73"), "/api/\u{0900}/s");
    assert_eq!(decode_hono_path("/api/%FF%25%73"), "/api/%FF%2525s");
    assert_eq!(decode_hono_path("/api/%FF%25/%73"), "/api/%FF%2525/s");
}

#[test]
fn shadow_log_redacts_nested_encoded_comma_and_deep_queries() {
    let mut deep10_payload = "token=DEEP10SEC".to_string();
    for _ in 0..10 {
        deep10_payload = encode_uri_component(&deep10_payload);
    }
    let deep10_uri = format!("/api/bots/status?payload={deep10_payload}");
    let cases = [
        (
            "/api/bots/status?redirect=https://example.test/cb?token=SECRET1",
            "SECRET1",
        ),
        (
            "/api/bots/status?redirect=https%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DSECRET2",
            "SECRET2",
        ),
        (
            "/api/bots/status?redirect=https%253A%252F%252Fexample.test%252Fcb%253Ftoken%253DSECRET_DBL",
            "SECRET_DBL",
        ),
        ("/api/bots/status?a=1,token=part3,tail3", "tail3"),
        (
            "/api/bots/status?a=1?b=1?c=1?d=1?e=1?f=1?g=1?h=1?i=1?token=DEEPSEC",
            "DEEPSEC",
        ),
        ("/api/bots/status?token[]=SEC_BRK1", "SEC_BRK1"),
        ("/api/bots/status?user[token]=SEC_BRK2", "SEC_BRK2"),
        ("/api/bots/status?user[key]=SEC_BRK3", "SEC_BRK3"),
        ("/api/bots/status?token%5B%5D=SEC_BRK4", "SEC_BRK4"),
        ("/api/bots/status?token%C3%BC=SEC_UNI", "SEC_UNI"),
        ("/api/bots/status?token%3DSEC_NOEQ", "SEC_NOEQ"),
        ("/api/bots/status?a=1%3Btoken%3DSEC_SEMI", "SEC_SEMI"),
        (deep10_uri.as_str(), "DEEP10SEC"),
    ];
    for (raw_uri, secret) in cases {
        let uri: http::Uri = raw_uri.parse().expect("parse test uri");
        let redacted = redact_uri_path(&uri);
        assert!(!redacted.contains(secret), "leaked {secret} in {redacted}");
        assert!(
            redacted.contains("[REDACTED]"),
            "missing marker in {redacted}"
        );
    }
    let nested_pct: http::Uri =
        "/api/bots/status?redirect=https%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DSECRET2"
            .parse()
            .expect("parse nested pct");
    assert_eq!(
        redact_uri_path(&nested_pct),
        "/api/bots/status?redirect=[REDACTED]"
    );
    let nested_double_pct: http::Uri =
        "/api/bots/status?redirect=https%253A%252F%252Fexample.test%252Fcb%253Ftoken%253DSECRET_DBL"
            .parse()
            .expect("parse nested double pct");
    assert_eq!(
        redact_uri_path(&nested_double_pct),
        "/api/bots/status?redirect=[REDACTED]"
    );
    let comma_keep: http::Uri = "/api/bots/status?a=1,token=part3,tail3"
        .parse()
        .expect("parse comma keep");
    assert_eq!(
        redact_uri_path(&comma_keep),
        "/api/bots/status?a=1,token=[REDACTED]"
    );
    let comma_pct_keep: http::Uri = "/api/bots/status?a=1,token=part,100%25"
        .parse()
        .expect("parse comma pct keep");
    assert_eq!(
        redact_uri_path(&comma_pct_keep),
        "/api/bots/status?a=1,token=[REDACTED]"
    );
    let semi_pct_keep: http::Uri = "/api/bots/status?a=1;token=part;100%25"
        .parse()
        .expect("parse semi pct keep");
    assert_eq!(
        redact_uri_path(&semi_pct_keep),
        "/api/bots/status?a=1;token=[REDACTED]"
    );
    let key_with_eq_redirect: http::Uri =
        "/api/bots/status?redirect%3Dhttps%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DSECRET=ignored"
            .parse()
            .expect("parse key with encoded eq redirect");
    let redacted_key_redirect = redact_uri_path(&key_with_eq_redirect);
    assert!(!redacted_key_redirect.contains("SECRET"));
    assert_eq!(
        redacted_key_redirect,
        "/api/bots/status?[REDACTED]=[REDACTED]"
    );
    let key_with_eq_token: http::Uri = "/api/bots/status?token%3DSEC1=SEC2"
        .parse()
        .expect("parse key with encoded eq token");
    let redacted_key_token = redact_uri_path(&key_with_eq_token);
    assert!(!redacted_key_token.contains("SEC1"));
    assert!(!redacted_key_token.contains("SEC2"));
    assert_eq!(redacted_key_token, "/api/bots/status?[REDACTED]=[REDACTED]");
    let key_double_encoded_code: http::Uri = "/api/bots/status?%2563ode%253DSEC1=SEC2"
        .parse()
        .expect("parse key double encoded code");
    let redacted_key_code = redact_uri_path(&key_double_encoded_code);
    assert!(!redacted_key_code.contains("SEC1"));
    assert!(!redacted_key_code.contains("SEC2"));
    assert_eq!(redacted_key_code, "/api/bots/status?[REDACTED]=[REDACTED]");
    let deep_comma_pct: http::Uri = "/api/bots/status?a=1,token=part,%252525252525252525tail"
        .parse()
        .expect("parse deep comma pct");
    let redacted_deep_comma = redact_uri_path(&deep_comma_pct);
    assert!(!redacted_deep_comma.contains("part"));
    assert!(!redacted_deep_comma.contains("tail"));
    assert_eq!(redacted_deep_comma, "/api/bots/status?a=1,token=[REDACTED]");
    let mut eight_layer_eq = "b=2".to_string();
    for _ in 0..8 {
        eight_layer_eq = encode_uri_component(&eight_layer_eq);
    }
    let eighth_layer_uri: http::Uri = format!("/api/bots/status?a=1,token=part,{eight_layer_eq}")
        .parse()
        .expect("parse 8th layer eq uri");
    assert_eq!(
        redact_uri_path(&eighth_layer_uri),
        "/api/bots/status?a=1,token=[REDACTED],[REDACTED]"
    );
    let safe_pct: http::Uri = "/api/bots/status?msg=100%25ok"
        .parse()
        .expect("parse safe pct");
    assert_eq!(redact_uri_path(&safe_pct), "/api/bots/status?msg=100%25ok");

    for (raw_grant_uri, suffix) in [
        ("/api/remote-image/grant-secret-999", ""),
        ("/api/remote-image/grant-secret-999?x=1", "?x=1"),
        ("/api/remote-image/grant-secret-999/extra?x=1", "/extra?x=1"),
        ("/api/foo/../remote-image/grant-secret-999?x=1", "?x=1"),
    ] {
        let parsed: http::Uri = raw_grant_uri.parse().expect("parse remote image grant uri");
        let redacted = redact_uri_path(&parsed);
        assert!(
            !redacted.contains("grant-secret-999"),
            "leaked grant id in {redacted}"
        );
        assert!(
            redacted.starts_with("/api/remote-image/[REDACTED sha256:"),
            "unexpected redacted grant path: {redacted}"
        );
        if !suffix.is_empty() {
            assert!(
                redacted.ends_with(suffix),
                "expected suffix {suffix} in {redacted}"
            );
        }
    }
    let grant_base: http::Uri = "/api/remote-image"
        .parse()
        .expect("parse base remote image");
    assert_eq!(redact_uri_path(&grant_base), "/api/remote-image");

    for (q_uri, expected_q) in [
        (
            "/api/health?x=Bearer%09SYNTHETIC",
            "/api/health?x=[REDACTED]",
        ),
        (
            "/api/health?x=Bearer%0CSYNTHETIC",
            "/api/health?x=[REDACTED]",
        ),
        (
            "/api/health?x=Bearer%09SYNTHETIC?",
            "/api/health?x=[REDACTED]",
        ),
        (
            "/api/health?x=Bearer%20SYNTHETIC;a=b",
            "/api/health?x=[REDACTED]",
        ),
    ] {
        let parsed: http::Uri = q_uri.parse().expect("parse bearer query uri");
        let redacted = redact_uri_path(&parsed);
        assert!(
            !redacted.contains("SYNTHETIC"),
            "leaked SYNTHETIC in {redacted} from {q_uri}"
        );
        assert_eq!(redacted, expected_q);
    }

    for (nested_grant_uri, grant_needle) in [
        (
            "/api/auth?next=/api/remote-image/grant-q-888",
            "grant-q-888",
        ),
        (
            "/api/auth?next=http://127.0.0.1:4317/api/remote-image/grant-q-888",
            "grant-q-888",
        ),
        (
            "/api/auth?next=%2Fapi%2Fremote-image%2Fgrant-q-888",
            "grant-q-888",
        ),
        ("/api/health?/api/remote-image/grant-q-888", "grant-q-888"),
        (
            "/api/health?%2Fapi%2Fremote-image%2Fgrant-q-889",
            "grant-q-889",
        ),
        (
            "/api/health?x=%2Fapi%2Fremote-image%2Fgrant-sub;a=b",
            "grant-sub",
        ),
        (
            "/api/health?x=%2Fapi%2Fremote-image%2Fgrant-sub,a=b",
            "grant-sub",
        ),
        (
            "/api/health?next=%252Fapi%252Fremote-image%252Fgrant-dbl",
            "grant-dbl",
        ),
        (
            "/api/health?next=%2Fapi%2Fremote-image%2Fgrant-nq?foo=bar",
            "grant-nq",
        ),
        ("/api/health?a?/api/remote-image/GRANT=1", "GRANT"),
        ("/api/health?a?%2Fapi%2Fremote-image%2FGRANT=1", "GRANT"),
        ("/api/remote-image/grant-dotdot/..", "grant-dotdot"),
        ("/api/remote-image/grant-dotdot/../..", "grant-dotdot"),
        ("/api/remote-image/./grant-dot", "grant-dot"),
        ("/api/remote-image/foo/../grant-after", "grant-after"),
        ("/api/remote-image//../grant-empty-seg", "grant-empty-seg"),
        ("/api/remote-image/foo%5Cbar/../grant-real", "grant-real"),
        ("/api/remote-image%5Cgrant-bs-raw", "grant-bs-raw"),
        (
            "/api/remote-image/.%2e/remote-image/grant-mixed-dot",
            "grant-mixed-dot",
        ),
        (
            "/api/remote-image/%2e./remote-image/grant-mixed-dot2",
            "grant-mixed-dot2",
        ),
        (
            "/api/remote-image/grant-1/remote-image%5Cfoo/../grant-2",
            "grant-2",
        ),
        (
            "/api/remote-image/grant-a/foo//../remote-image//../grant-b",
            "grant-b",
        ),
    ] {
        let parsed: http::Uri = nested_grant_uri.parse().expect("parse nested grant query");
        let redacted = redact_uri_path(&parsed);
        assert!(
            !redacted.contains(grant_needle),
            "leaked {grant_needle} in {redacted}"
        );
        assert!(
            redacted.contains("[REDACTED sha256:"),
            "missing sha256 marker in {redacted}"
        );
    }

    let encoded_grant_q_uri: http::Uri =
        "/api/health?next=%2Fapi%2Fremote-image%2Fgrant-nq2%3Ftoken%3Dsec"
            .parse()
            .expect("parse encoded grant query");
    let redacted_encoded_q = redact_uri_path(&encoded_grant_q_uri);
    assert!(
        !redacted_encoded_q.contains("grant-nq2"),
        "leaked in {redacted_encoded_q}"
    );
    assert!(
        !redacted_encoded_q.contains("sec"),
        "leaked sec in {redacted_encoded_q}"
    );
    assert_eq!(redacted_encoded_q, "/api/health?next=[REDACTED]");

    for dual_grant_path in [
        "/api/remote-image/grant-a/%2Fremote-image%2Fgrant-b",
        "/api/remote-image/grant-a/%252Fremote-image%252Fgrant-b",
    ] {
        let parsed: http::Uri = dual_grant_path.parse().expect("parse dual grant path");
        let redacted = redact_uri_path(&parsed);
        assert!(
            !redacted.contains("grant-a"),
            "leaked grant-a in {redacted}"
        );
        assert!(
            !redacted.contains("grant-b"),
            "leaked grant-b in {redacted}"
        );
        assert_eq!(
            redacted.matches("[REDACTED sha256:").count(),
            2,
            "expected two redacted markers in {redacted}"
        );
    }

    let mut deep_grant = "/api/remote-image/grant-deep-9".to_string();
    for _ in 0..9 {
        deep_grant = encode_uri_component(&deep_grant);
    }
    let deep_grant_uri: http::Uri = format!("/api/health?next={deep_grant}")
        .parse()
        .expect("parse deep encoded grant");
    assert_eq!(
        redact_uri_path(&deep_grant_uri),
        "/api/health?next=[REDACTED]"
    );

    for (frag_grant_uri, frag_needle) in [
        (
            "http://127.0.0.1:4317/dashboard#/remote-image/grant-f-999",
            "grant-f-999",
        ),
        (
            "http://127.0.0.1:4317/dashboard#%2Fremote-image%2Fgrant-frag",
            "grant-frag",
        ),
        (
            "http://127.0.0.1:4317/dashboard#%2Fremote-image%2Fgrant-frag2?a=1",
            "grant-frag2",
        ),
    ] {
        let mut hdr_frag_grant = HeaderMap::new();
        hdr_frag_grant.insert(REFERER, HeaderValue::from_static(frag_grant_uri));
        let redacted_frag_grant = redact_headers(&hdr_frag_grant);
        let frag_ref = redacted_frag_grant.get("referer").expect("frag referer");
        assert!(
            !frag_ref.contains(frag_needle),
            "leaked {frag_needle} in {frag_ref}"
        );
        assert!(
            frag_ref.contains("#/remote-image/[REDACTED sha256:"),
            "unexpected frag grant redaction: {frag_ref}"
        );
    }

    let mut hdr_grant = HeaderMap::new();
    hdr_grant.insert(
        REFERER,
        HeaderValue::from_static("http://127.0.0.1:4317/api/remote-image/grant-hdr-777?a=1"),
    );
    hdr_grant.insert(
        LOCATION,
        HeaderValue::from_static("/api/remote-image/grant-hdr-777"),
    );
    let redacted_grant_hdrs = redact_headers(&hdr_grant);
    let ref_val = redacted_grant_hdrs.get("referer").expect("referer");
    assert!(
        !ref_val.contains("grant-hdr-777"),
        "leaked in referer: {ref_val}"
    );
    assert!(
        ref_val.starts_with("http://127.0.0.1:4317/api/remote-image/[REDACTED sha256:")
            && ref_val.ends_with("?a=1"),
        "unexpected referer redaction: {ref_val}"
    );
    let loc_val = redacted_grant_hdrs.get("location").expect("location");
    assert!(
        !loc_val.contains("grant-hdr-777"),
        "leaked in location: {loc_val}"
    );
    assert!(
        loc_val.starts_with("/api/remote-image/[REDACTED sha256:"),
        "unexpected location redaction: {loc_val}"
    );

    let mut hdr_rel_grant = HeaderMap::new();
    hdr_rel_grant.insert(
        LOCATION,
        HeaderValue::from_static("remote-image/grant-rel-555"),
    );
    hdr_rel_grant.insert(
        REFERER,
        HeaderValue::from_static("./remote-image/grant-rel-666"),
    );
    let redacted_rel_hdrs = redact_headers(&hdr_rel_grant);
    let rel_loc = redacted_rel_hdrs.get("location").expect("rel location");
    assert!(!rel_loc.contains("grant-rel-555"), "leaked in {rel_loc}");
    assert!(
        rel_loc.starts_with("remote-image/[REDACTED sha256:"),
        "unexpected rel location: {rel_loc}"
    );
    let rel_ref = redacted_rel_hdrs.get("referer").expect("rel referer");
    assert!(!rel_ref.contains("grant-rel-666"), "leaked in {rel_ref}");
    assert!(
        rel_ref.contains("remote-image/[REDACTED sha256:"),
        "unexpected rel referer: {rel_ref}"
    );

    for (hdr_url, bs_needle) in [
        (
            "http://127.0.0.1:4317\\api\\remote-image\\grant-bs-1",
            "grant-bs-1",
        ),
        ("/api\\remote-image\\grant-bs-2", "grant-bs-2"),
        ("/api/remote-image\\grant-bs-3", "grant-bs-3"),
        ("/api/remote-image%5Cgrant-bs-4", "grant-bs-4"),
        (
            "http://127.0.0.1:4317/api/re\tmote-image/grant-tab-1",
            "grant-tab-1",
        ),
        ("/api/re%09mote-image/grant-tab-2", "grant-tab-2"),
        (
            "http://127.0.0.1:4317\\api\\re\tmote-image\\grant-tab-3",
            "grant-tab-3",
        ),
        ("/api/remote-image//../grant-empty-seg", "grant-empty-seg"),
    ] {
        let mut h = HeaderMap::new();
        h.insert(REFERER, HeaderValue::from_static(hdr_url));
        h.insert(LOCATION, HeaderValue::from_static(hdr_url));
        let got = redact_headers(&h);
        for key in ["referer", "location"] {
            let val = got.get(key).expect("header present");
            assert!(!val.contains(bs_needle), "leaked {bs_needle} in {val}");
            assert!(
                val.contains("[REDACTED sha256:"),
                "missing sha256 marker for {hdr_url}: {val}"
            );
        }
    }
    let mut h_non_grant_bs = HeaderMap::new();
    h_non_grant_bs.insert(REFERER, HeaderValue::from_static("/api/sessions/a\\b"));
    assert_eq!(
        redact_headers(&h_non_grant_bs)
            .get("referer")
            .map(String::as_str),
        Some("/api/sessions/a\\b")
    );

    let mut hdr_tab_bearer = HeaderMap::new();
    hdr_tab_bearer.insert(
        REFERER,
        HeaderValue::from_static("http://127.0.0.1:4317/cb?x=Bearer%09TAB_TOK"),
    );
    let redacted_tab_hdrs = redact_headers(&hdr_tab_bearer);
    let tab_ref = redacted_tab_hdrs.get("referer").expect("tab referer");
    assert!(!tab_ref.contains("TAB_TOK"), "leaked TAB_TOK in {tab_ref}");
    assert_eq!(tab_ref, "[REDACTED]");

    let mut hdrs = HeaderMap::new();
    hdrs.insert(
        REFERER,
        HeaderValue::from_static(
            "http://127.0.0.1:4100/dashboard?token=REF_SEC&redirect=https://x/cb?token=NEST_REF",
        ),
    );
    hdrs.insert(
        LOCATION,
        HeaderValue::from_static("http://127.0.0.1:4100/cb#access_token=FRAG_SEC&ok=1"),
    );
    let redacted_hdrs = redact_headers(&hdrs);
    let ref_val = redacted_hdrs.get("referer").expect("referer");
    assert!(!ref_val.contains("REF_SEC"));
    assert!(!ref_val.contains("NEST_REF"));
    assert!(ref_val.contains("[REDACTED]"));
    let loc_val = redacted_hdrs.get("location").expect("location");
    assert!(!loc_val.contains("FRAG_SEC"));
    assert!(loc_val.contains("access_token=[REDACTED]"));

    for (frag_input, forbidden, expected_frag) in [
        (
            "http://127.0.0.1:4100/dashboard#token=REF_SEC?part2",
            &["REF_SEC", "part2"][..],
            "http://127.0.0.1:4100/dashboard#token=[REDACTED]",
        ),
        (
            "http://127.0.0.1:4100/dashboard#token%3DREF_SEC?part2",
            &["REF_SEC", "part2"][..],
            "http://127.0.0.1:4100/dashboard#[REDACTED]",
        ),
        (
            "http://127.0.0.1:4100/dashboard#token%3DREF_SEC?x=1",
            &["REF_SEC"][..],
            "http://127.0.0.1:4100/dashboard#[REDACTED]?x=[REDACTED]",
        ),
        (
            "http://127.0.0.1:4100/dashboard#/cb?token=REF_SEC",
            &["REF_SEC"][..],
            "http://127.0.0.1:4100/dashboard#/cb?token=[REDACTED]",
        ),
        (
            "http://127.0.0.1:4100/dashboard#a=1?token=REF_SEC",
            &["REF_SEC"][..],
            "http://127.0.0.1:4100/dashboard#a=1?token=[REDACTED]",
        ),
    ] {
        let mut h = HeaderMap::new();
        h.insert(REFERER, HeaderValue::from_static(frag_input));
        let got = redact_headers(&h)
            .get("referer")
            .cloned()
            .expect("frag referer");
        for needle in forbidden {
            assert!(
                !got.contains(needle),
                "leaked {needle} in {got} for {frag_input}"
            );
        }
        assert_eq!(
            got, expected_frag,
            "unexpected fragment redaction for {frag_input}"
        );
    }

    for bearer_or_cookie in [
        "http://127.0.0.1:4100/cb?auth=Bearer%20tok",
        "http://127.0.0.1:4100/Bearer secret-tok",
        "http://127.0.0.1:4100/cb?auth=Bearer+abc123",
        "http://127.0.0.1:4100/cb?auth=Bearer%2520abc123",
        "http://127.0.0.1:4100/cb?c=codeden%255Ftoken%255F4100=xyz",
    ] {
        let mut h = HeaderMap::new();
        h.insert(REFERER, HeaderValue::from_static(bearer_or_cookie));
        assert_eq!(
            redact_headers(&h).get("referer").map(String::as_str),
            Some("[REDACTED]"),
            "failed redacting {bearer_or_cookie}"
        );
    }
}

#[test]
fn encode_uri_component_matches_js_semantics() {
    assert_eq!(
        encode_uri_component("tok%20with%25pct_0123456789abcdef"),
        "tok%2520with%2525pct_0123456789abcdef"
    );
    assert_eq!(encode_uri_component("AZaz09-_.!~*'()"), "AZaz09-_.!~*'()");
    assert_eq!(
        encode_uri_component("a b/c=d?e#f;ü"),
        "a%20b%2Fc%3Dd%3Fe%23f%3B%C3%BC"
    );
}

#[test]
fn boot_hold_matches_all_14_ts_route_patterns() {
    let blocked = [
        "/api/sessions",
        "/api/sessions/",
        "/api/af/start",
        "/api/af/publish",
        "/api/bots/tickets/dispatch",
        "/api/bots/workflows",
        "/api/bots/watches",
        "/api/automations/auto-1/run",
        "/api/sessions/sess-1/fork",
        "/api/sessions/sess-1/handoff",
        "/api/sessions/sess-1/review",
        "/api/sessions/sess-1/side-chat",
        "/api/sessions/sess-1/messages",
        "/api/sessions/sess-1/compact",
        "/api/sessions/sess-1/queue/q-9/send-now",
        "/api/bots/bot-1/runs",
        "/api/bots/bot-1/messages",
        "/api/bots/bot-1/routines/rt-1/run",
        "/api/bots/bot-1/workflows/wf-1/run",
        "/api/bots/bot-1/approvals/ap-1/execute",
        "/api/orchestration/orchestrator",
        "/api/orchestration/orchestrator/messages",
        "/api/orchestration/orchestrator/start-fresh",
        "/api/orchestration/home/project-request",
        "/api/orchestration/projects/proj-1/pm",
        "/api/orchestration/projects/proj-1/pm/messages",
        "/api/orchestration/projects/proj-1/pm/start-fresh",
        "/api/personal-connections/device/insert",
    ];
    for path in blocked {
        assert!(
            is_boot_hold_blocked_start_path("POST", path),
            "expected POST {path} to be blocked"
        );
        assert!(
            !is_boot_hold_blocked_start_path("GET", path),
            "expected GET {path} not to be blocked"
        );
    }

    let allowed = [
        "/api/health",
        "/api/host/status",
        "/api/host/resume",
        "/api/bots/bot-1/routines/rt-1",
        "/api/sessions/sess-1/diff",
        "/api/orchestration/projects/proj-1/pm/unknown",
    ];
    for path in allowed {
        assert!(
            !is_boot_hold_blocked_start_path("POST", path),
            "expected POST {path} to be allowed"
        );
    }
}

#[test]
fn config_startup_guards_and_token_file() {
    let token_path = temp_path("tok", "txt");
    write_token_file(&token_path, &format!("{TEST_TOKEN}\n"));
    let mode_path = temp_path("mode", "txt");
    std::fs::write(&mode_path, "boot-hold\n").expect("write mode file");
    let cfg_lock_home = temp_path("cfg-lock", "dir");

    let cfg = Config::from_args(vec![
        "af-desk-server".into(),
        "--port".into(),
        "0".into(),
        "--token-file".into(),
        token_path.display().to_string(),
        "--headless-host".into(),
        "--host-mode-file".into(),
        mode_path.display().to_string(),
        "--allowed-origin".into(),
        "http://localhost:5173".into(),
        "--resume-cmd".into(),
        "true".into(),
        "--lock-home".into(),
        cfg_lock_home.display().to_string(),
    ])
    .expect("parse valid config");
    assert_eq!(cfg.token, TEST_TOKEN);
    assert_eq!(cfg.host_mode, HostMode::BootHold);
    assert_eq!(cfg.allowed_origins, vec!["http://localhost:5173"]);
    assert_eq!(cfg.resume_cmd.as_deref(), Some("true"));
    assert_eq!(cfg.lock_home, cfg_lock_home);

    assert!(matches!(
        resolve_lock_home(None, None, None, None),
        Err(ConfigError::MissingLockHome)
    ));
    assert!(matches!(
        resolve_lock_home(None, Some(""), Some(""), Some("")),
        Err(ConfigError::MissingLockHome)
    ));
    assert_eq!(
        resolve_lock_home(
            None,
            Some("/tmp/afdesk-lock"),
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-lock")
        )
        .expect("prefer AFDESK_LOCK_HOME"),
        PathBuf::from("/tmp/afdesk-lock")
    );
    assert_eq!(
        resolve_lock_home(
            None,
            None,
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-lock")
        )
        .expect("prefer AFDESK_HOME before CODEDEN_HOME"),
        PathBuf::from("/tmp/afdesk-home")
    );
    assert_eq!(
        resolve_lock_home(None, None, None, Some(" /tmp/codeden space "))
            .expect("preserve whitespace verbatim"),
        PathBuf::from(" /tmp/codeden space ")
    );
    assert!(matches!(
        resolve_lock_home_for_mode(
            None,
            None,
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-home"),
            true
        ),
        Err(ConfigError::MissingStranglerLockHome)
    ));
    assert_eq!(
        resolve_lock_home_for_mode(
            None,
            Some("/tmp/dedicated-strangler-lock"),
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-home"),
            true
        )
        .expect("strangler accepts AFDESK_LOCK_HOME"),
        PathBuf::from("/tmp/dedicated-strangler-lock")
    );
    assert_eq!(
        resolve_lock_home_for_mode(
            Some(PathBuf::from("/tmp/cli-strangler-lock")),
            None,
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-home"),
            true
        )
        .expect("strangler accepts explicit --lock-home"),
        PathBuf::from("/tmp/cli-strangler-lock")
    );
    assert!(paths_refer_to_same_dir(
        Path::new("/tmp/ts-same/./"),
        Path::new("/tmp/ts-same/")
    ));
    assert!(matches!(
        resolve_lock_home_for_mode(
            Some(PathBuf::from("/tmp/afdesk-home/./")),
            None,
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-home"),
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert!(matches!(
        resolve_lock_home_for_mode(
            None,
            Some("/tmp/codeden-home/"),
            Some("/tmp/afdesk-home"),
            Some("/tmp/codeden-home"),
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert_eq!(
        resolve_lock_home_for_mode(
            Some(PathBuf::from("/tmp/afdesk-home")),
            None,
            Some("/tmp/afdesk-home"),
            None,
            false
        )
        .expect("standalone permits sharing AFDESK_HOME"),
        PathBuf::from("/tmp/afdesk-home")
    );
    let empty_home_res = UserHomeResolution {
        dirs: Vec::new(),
        account_home_resolved: false,
    };
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/tmp/custom-legacy/./")),
            None,
            None,
            None,
            &[PathBuf::from("/tmp/custom-legacy")],
            &empty_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    let fake_user_home = PathBuf::from("/tmp/fake-user-home");
    let fake_home_res = UserHomeResolution {
        dirs: vec![fake_user_home.clone()],
        account_home_resolved: true,
    };
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(fake_user_home.join(".agentflow-desk")),
            None,
            None,
            None,
            &[],
            &fake_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            None,
            fake_user_home.join(".codeden").to_str(),
            None,
            None,
            &[],
            &fake_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/tmp/unknown-user/.agentflow-desk/.")),
            None,
            None,
            None,
            &[],
            &empty_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/tmp/unknown-user/.codeden")),
            None,
            None,
            None,
            &[],
            &empty_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert_eq!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/tmp/dedicated-lock")),
            None,
            None,
            None,
            &[],
            &empty_home_res,
            true
        )
        .expect("empty user_homes permits dedicated lock dir"),
        PathBuf::from("/tmp/dedicated-lock")
    );
    if std::env::var_os("AFDESK_LOCK_HOME").is_none()
        && std::env::var_os("AFDESK_HOME").is_none()
        && std::env::var_os("CODEDEN_HOME").is_none()
    {
        let missing_lock_err = Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
        ])
        .expect_err("missing lock home must fail closed");
        assert!(matches!(missing_lock_err, ConfigError::MissingLockHome));
    }

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token".into(),
            TEST_TOKEN.into(),
            "--lock-home".into(),
            cfg_lock_home.display().to_string(),
        ])
        .is_err()
    );

    let cds_token_path = temp_path("cds-tok", "txt");
    write_token_file(&cds_token_path, "cds_0123456789abcdef0123456789abcdef\n");
    let cds_err = Config::from_args(vec![
        "af-desk-server".into(),
        "--port".into(),
        "0".into(),
        "--token-file".into(),
        cds_token_path.display().to_string(),
        "--headless-host".into(),
        "--host-mode".into(),
        "normal".into(),
        "--lock-home".into(),
        cfg_lock_home.display().to_string(),
    ])
    .expect_err("cds_ install token must fail closed");
    assert!(matches!(cds_err, ConfigError::ReservedTokenPrefix));
    let _ = std::fs::remove_file(cds_token_path);

    let short_token_path = temp_path("short-tok", "txt");
    write_token_file(&short_token_path, "too-short\n");
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            short_token_path.display().to_string(),
            "--lock-home".into(),
            cfg_lock_home.display().to_string(),
        ])
        .is_err()
    );
    let _ = std::fs::remove_file(short_token_path);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let bad_perm_path = temp_path("perm-tok", "txt");
        std::fs::write(&bad_perm_path, TEST_TOKEN).expect("write bad perm token");
        std::fs::set_permissions(&bad_perm_path, std::fs::Permissions::from_mode(0o640))
            .expect("chmod 0640");
        assert!(
            Config::from_args(vec![
                "af-desk-server".into(),
                "--port".into(),
                "0".into(),
                "--token-file".into(),
                bad_perm_path.display().to_string(),
                "--lock-home".into(),
                cfg_lock_home.display().to_string(),
            ])
            .is_err()
        );
        let _ = std::fs::remove_file(bad_perm_path);
    }

    let missing_mode_path = temp_path("missing-mode", "txt");
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--headless-host".into(),
            "--host-mode-file".into(),
            missing_mode_path.display().to_string(),
            "--lock-home".into(),
            cfg_lock_home.display().to_string(),
        ])
        .is_err()
    );

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--host-mode".into(),
            "boot-hold".into(),
            "--lock-home".into(),
            cfg_lock_home.display().to_string(),
        ])
        .is_err()
    );

    let quarantine_mode_path = temp_path("quarantine-mode", "txt");
    std::fs::write(&quarantine_mode_path, "quarantine\n").expect("write quarantine mode");
    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--headless-host".into(),
            "--host-mode-file".into(),
            quarantine_mode_path.display().to_string(),
            "--lock-home".into(),
            cfg_lock_home.display().to_string(),
        ])
        .is_err()
    );
    let _ = std::fs::remove_file(quarantine_mode_path);

    assert!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            token_path.display().to_string(),
            "--headless-host".into(),
            "--host-mode".into(),
            "normal".into(),
            "--host-mode-file".into(),
            mode_path.display().to_string(),
            "--lock-home".into(),
            cfg_lock_home.display().to_string(),
        ])
        .is_err()
    );

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut no_lock_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    no_lock_cmd
        .env_remove("AFDESK_HOME")
        .env_remove("AFDESK_LOCK_HOME")
        .env_remove("CODEDEN_HOME")
        .args(["--port", "0", "--token-file", token_path.to_str().unwrap()]);
    let no_lock_out = run_command_with_timeout(&mut no_lock_cmd, Duration::from_secs(5));
    assert!(!no_lock_out.status.success());
    assert!(String::from_utf8_lossy(&no_lock_out.stderr).contains("missing required lock home"));

    let mut strangler_no_lock_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    strangler_no_lock_cmd
        .env("AFDESK_HOME", "/tmp/ts-afdesk-home")
        .env("CODEDEN_HOME", "/tmp/ts-codeden-home")
        .env_remove("AFDESK_LOCK_HOME")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
        ]);
    let strangler_no_lock_out =
        run_command_with_timeout(&mut strangler_no_lock_cmd, Duration::from_secs(5));
    assert!(!strangler_no_lock_out.status.success());
    assert!(
        String::from_utf8_lossy(&strangler_no_lock_out.stderr)
            .contains("--legacy-upstream requires dedicated --lock-home or AFDESK_LOCK_HOME")
    );

    let mut shared_cli_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    shared_cli_cmd
        .env("AFDESK_HOME", "/tmp/ts-afdesk-shared")
        .env("CODEDEN_HOME", "/tmp/ts-codeden-shared")
        .env_remove("AFDESK_LOCK_HOME")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
            "--lock-home",
            "/tmp/ts-afdesk-shared/./",
        ]);
    let shared_cli_out = run_command_with_timeout(&mut shared_cli_cmd, Duration::from_secs(5));
    assert!(!shared_cli_out.status.success());
    assert!(
        String::from_utf8_lossy(&shared_cli_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );

    let mut shared_env_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    shared_env_cmd
        .env("AFDESK_HOME", "/tmp/ts-afdesk-shared")
        .env("CODEDEN_HOME", "/tmp/ts-codeden-shared")
        .env("AFDESK_LOCK_HOME", "/tmp/ts-codeden-shared/.")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
        ]);
    let shared_env_out = run_command_with_timeout(&mut shared_env_cmd, Duration::from_secs(5));
    assert!(!shared_env_out.status.success());
    assert!(
        String::from_utf8_lossy(&shared_env_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );

    let mut shared_legacy_flag_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    shared_legacy_flag_cmd
        .env_remove("AFDESK_HOME")
        .env_remove("CODEDEN_HOME")
        .env_remove("AFDESK_LOCK_HOME")
        .env_remove("AFDESK_LEGACY_HOME")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
            "--legacy-home",
            "/tmp/ts-custom-legacy-home",
            "--lock-home",
            "/tmp/ts-custom-legacy-home/.",
        ]);
    let shared_legacy_flag_out =
        run_command_with_timeout(&mut shared_legacy_flag_cmd, Duration::from_secs(5));
    assert!(!shared_legacy_flag_out.status.success());
    assert!(
        String::from_utf8_lossy(&shared_legacy_flag_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );

    let mut shared_legacy_env_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    shared_legacy_env_cmd
        .env_remove("AFDESK_HOME")
        .env_remove("CODEDEN_HOME")
        .env("AFDESK_LEGACY_HOME", "/tmp/ts-env-legacy-home")
        .env("AFDESK_LOCK_HOME", "/tmp/ts-env-legacy-home/")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
        ]);
    let shared_legacy_env_out =
        run_command_with_timeout(&mut shared_legacy_env_cmd, Duration::from_secs(5));
    assert!(!shared_legacy_env_out.status.success());
    assert!(
        String::from_utf8_lossy(&shared_legacy_env_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );

    let mut dual_legacy_env_match_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    dual_legacy_env_match_cmd
        .env_remove("AFDESK_HOME")
        .env_remove("CODEDEN_HOME")
        .env_remove("AFDESK_LOCK_HOME")
        .env("AFDESK_LEGACY_HOME", "/tmp/ts-env-legacy-home")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
            "--legacy-home",
            "/tmp/ts-cli-legacy-home",
            "--lock-home",
            "/tmp/ts-env-legacy-home/.",
        ]);
    let dual_legacy_env_match_out =
        run_command_with_timeout(&mut dual_legacy_env_match_cmd, Duration::from_secs(5));
    assert!(!dual_legacy_env_match_out.status.success());
    assert!(
        String::from_utf8_lossy(&dual_legacy_env_match_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );

    let fake_home = temp_path("fake-home-env", "dir");
    let default_ts_dir = fake_home.join(".agentflow-desk");
    let mut default_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    default_cmd
        .env_remove("AFDESK_HOME")
        .env_remove("CODEDEN_HOME")
        .env_remove("AFDESK_LOCK_HOME")
        .env_remove("AFDESK_LEGACY_HOME")
        .env("HOME", &fake_home)
        .env("USERPROFILE", &fake_home)
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
            "--lock-home",
            default_ts_dir.to_str().unwrap(),
        ]);
    let shared_default_out = run_command_with_timeout(&mut default_cmd, Duration::from_secs(5));
    assert!(!shared_default_out.status.success());
    assert!(
        String::from_utf8_lossy(&shared_default_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );

    let cwd_home_dir = temp_path("cwd-empty-home", "dir");
    std::fs::create_dir_all(&cwd_home_dir).expect("create cwd_home_dir");
    let empty_home_ts_dir = cwd_home_dir.join(".agentflow-desk");
    let mut empty_home_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    empty_home_cmd
        .current_dir(&cwd_home_dir)
        .env_remove("AFDESK_HOME")
        .env_remove("CODEDEN_HOME")
        .env_remove("AFDESK_LOCK_HOME")
        .env_remove("AFDESK_LEGACY_HOME")
        .env("HOME", "")
        .env("USERPROFILE", "")
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--legacy-upstream",
            "http://127.0.0.1:1",
            "--lock-home",
            empty_home_ts_dir.to_str().unwrap(),
        ]);
    let empty_home_out = run_command_with_timeout(&mut empty_home_cmd, Duration::from_secs(5));
    assert!(!empty_home_out.status.success());
    assert!(
        String::from_utf8_lossy(&empty_home_out.stderr)
            .contains("--legacy-upstream cannot share lock home with TS data home")
    );
    let _ = std::fs::remove_dir_all(&cwd_home_dir);

    assert_eq!(
        translate_cookie_header_bytes(
            b"codeden_token_4317=STALE; theme=dark; codeden_token_4200=VALID",
            4200,
            4317
        ),
        b"theme=dark; codeden_token_4317=VALID"
    );
    assert_eq!(
        translate_cookie_header_bytes(
            b"codeden_session_4317=STALE; ; codeden_session_4200=VALID",
            4200,
            4317
        ),
        b"codeden_session_4317=VALID"
    );
    assert_eq!(
        translate_cookie_header_bytes(b"codeden_token_4317=SAME; theme=light", 4317, 4317),
        b"codeden_token_4317=SAME; theme=light"
    );
    assert_eq!(
        translate_cookie_header_bytes(
            b"note=\xff; codeden_token_4317=STALE; codeden_token_4200=VALID",
            4200,
            4317
        ),
        b"note=\xff; codeden_token_4317=VALID"
    );

    assert_eq!(parse_env_bool_flag("1"), Some(true));
    assert_eq!(parse_env_bool_flag(" TRUE "), Some(true));
    assert_eq!(parse_env_bool_flag("\u{feff}1"), Some(true));
    assert_eq!(parse_env_bool_flag("\u{feff}false\u{feff}"), Some(false));
    assert_eq!(parse_env_bool_flag("\u{0085}true"), None);
    assert_eq!(parse_env_bool_flag("0"), Some(false));
    assert_eq!(parse_env_bool_flag(" false "), Some(false));
    assert_eq!(parse_env_bool_flag("yes"), None);
    assert_eq!(parse_env_bool_flag(""), None);

    let bom_mode_path = temp_path("bom-mode", "txt");
    std::fs::write(&bom_mode_path, "\u{feff}boot-hold\n").expect("write bom mode");
    let padded_explicit = PathBuf::from(format!("\u{feff} {} \u{feff}", bom_mode_path.display()));
    assert_eq!(
        resolve_host_mode_file_path(Some(&padded_explicit)),
        bom_mode_path
    );
    assert_eq!(
        resolve_startup_host_mode(true, None, Some(&padded_explicit)).expect("resolve bom mode"),
        HostMode::BootHold
    );
    let mut env_bom_path_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    let env_bom_lock = temp_path("env-bom-lock", "dir");
    env_bom_path_cmd
        .env("AFDESK_HEADLESS_HOST", "1")
        .env(
            "AFDESK_HOST_MODE_FILE",
            format!("\u{feff} {} \u{feff}", bom_mode_path.display()),
        )
        .env("AFDESK_LOCK_HOME", &env_bom_lock)
        .args([
            "--port",
            "0",
            "--token-file",
            token_path.to_str().unwrap(),
            "--host-mode",
            "normal",
        ]);
    let env_bom_out = run_command_with_timeout(&mut env_bom_path_cmd, Duration::from_secs(5));
    assert!(!env_bom_out.status.success());
    assert!(
        String::from_utf8_lossy(&env_bom_out.stderr)
            .contains("conflicts with host mode file 'boot-hold'")
    );
    let _ = std::fs::remove_file(bom_mode_path);

    let quarantine_mode_path = temp_path("quarantine-mode", "txt");
    std::fs::write(&quarantine_mode_path, "quarantine\n").expect("write quarantine mode");
    let env_headless_lock = temp_path("env-headless-lock", "dir");
    let mut env_headless_cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    env_headless_cmd
        .env("AFDESK_HEADLESS_HOST", "1")
        .env("AFDESK_HOST_MODE_FILE", &quarantine_mode_path)
        .env("AFDESK_LOCK_HOME", &env_headless_lock)
        .args(["--port", "0", "--token-file", token_path.to_str().unwrap()]);
    let env_headless_out = run_command_with_timeout(&mut env_headless_cmd, Duration::from_secs(5));
    assert!(!env_headless_out.status.success());
    assert!(
        String::from_utf8_lossy(&env_headless_out.stderr)
            .contains("refusing to start in host mode 'quarantine'")
    );
    let _ = std::fs::remove_file(quarantine_mode_path);

    let cwd_for_res = temp_path("lock-res-cwd", "dir");
    let unresolved_home_res = UserHomeResolution {
        dirs: vec![cwd_for_res.clone()],
        account_home_resolved: false,
    };
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(cwd_for_res.join(".agentflow-desk")),
            None,
            None,
            None,
            &[],
            &unresolved_home_res,
            true,
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/other/place/.agentflow-desk")),
            None,
            None,
            None,
            &[],
            &unresolved_home_res,
            true,
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/other/place/.codeden")),
            None,
            None,
            None,
            &[],
            &unresolved_home_res,
            true,
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));
    assert_eq!(
        resolve_lock_home_with_home_resolution(
            Some(PathBuf::from("/other/place/dedicated-lock")),
            None,
            None,
            None,
            &[],
            &unresolved_home_res,
            true,
        )
        .expect("allow dedicated lock path"),
        PathBuf::from("/other/place/dedicated-lock")
    );

    let bom_tok_path = temp_path("bom-tok", "txt");
    write_token_file(&bom_tok_path, &format!("\u{feff}{TEST_TOKEN}\n"));
    let bom_tok_lock = temp_path("bom-tok-lock", "dir");
    let bom_tok_cfg = Config::from_args(vec![
        "af-desk-server".into(),
        "--port".into(),
        "0".into(),
        "--token-file".into(),
        bom_tok_path.display().to_string(),
        "--lock-home".into(),
        bom_tok_lock.display().to_string(),
    ])
    .expect("parse bom token file config");
    assert_eq!(bom_tok_cfg.token, TEST_TOKEN);
    let _ = std::fs::remove_file(bom_tok_path);

    let utf16_ok_path = temp_path("utf16-ok-tok", "txt");
    let utf16_ok = "\u{10000}".repeat(16);
    write_token_file(&utf16_ok_path, &utf16_ok);
    let utf16_lock = temp_path("utf16-tok-lock", "dir");
    let utf16_cfg = Config::from_args(vec![
        "af-desk-server".into(),
        "--port".into(),
        "0".into(),
        "--token-file".into(),
        utf16_ok_path.display().to_string(),
        "--lock-home".into(),
        utf16_lock.display().to_string(),
    ])
    .expect("accept 16 astral chars (32 UTF-16 code units)");
    assert_eq!(utf16_cfg.token, utf16_ok);
    let utf16_short_path = temp_path("utf16-short-tok", "txt");
    write_token_file(&utf16_short_path, &"\u{10000}".repeat(15));
    assert!(matches!(
        Config::from_args(vec![
            "af-desk-server".into(),
            "--port".into(),
            "0".into(),
            "--token-file".into(),
            utf16_short_path.display().to_string(),
            "--lock-home".into(),
            utf16_lock.display().to_string(),
        ]),
        Err(ConfigError::TokenTooShort)
    ));
    let _ = std::fs::remove_file(utf16_ok_path);
    let _ = std::fs::remove_file(utf16_short_path);

    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(mode_path);
}

#[test]
fn desk_server_lock_fail_closed_eperm_and_inode_guard() {
    assert!(interpret_kill_probe(true, ""));
    assert!(interpret_kill_probe(
        false,
        "kill: 1: Operation not permitted"
    ));
    assert!(interpret_kill_probe(false, "unexpected failure"));
    assert!(!interpret_kill_probe(
        false,
        "kill: 99999999: No such process"
    ));

    let lock_home = temp_path("lock-home", "dir");
    let mutex_path = lock_home.join("desk.server.lock.mutex");
    let mut lock = DeskServerLock::acquire(&lock_home).expect("acquire lock");
    assert!(lock.lock_path().exists());
    assert!(!mutex_path.exists());
    assert!(DeskServerLock::acquire(&lock_home).is_err());

    let replacement = b"1\n";
    let tmp_swap = lock.lock_path().with_file_name("swap-temp");
    std::fs::write(&tmp_swap, replacement).expect("write swap");
    std::fs::rename(&tmp_swap, lock.lock_path()).expect("swap inode");
    lock.release();
    assert!(lock.lock_path().exists());
    assert!(!mutex_path.exists());

    std::fs::write(lock.lock_path(), "99999999\n").expect("write stale pid");
    let mut reclaimed = DeskServerLock::acquire(&lock_home).expect("reclaim stale lock");
    reclaimed.release();
    assert!(!reclaimed.lock_path().exists());
    assert!(!mutex_path.exists());

    std::fs::write(reclaimed.lock_path(), format!("{}\n", std::process::id()))
        .expect("write live pid lock");
    assert!(DeskServerLock::acquire(&lock_home).is_err());

    let _ = std::fs::remove_dir_all(&lock_home);
}

#[tokio::test]
async fn auth_csp_redirect_and_security_match_ts() {
    let mut cfg = test_config(0, HostMode::Normal);
    cfg.allowed_origins = vec!["http://localhost:5173".to_string()];
    let server = spawn_server(cfg, None).await.expect("spawn server");
    let port = server.port();
    let ui_host_port = format!("{}:{port}", server.ui_host());

    assert!(!is_loopback_ip("::7f00:1".parse().unwrap()));
    assert!(is_loopback_ip("::1".parse().unwrap()));
    assert!(is_loopback_ip("127.0.0.1".parse().unwrap()));
    assert!(is_loopback_ip("::ffff:127.0.0.1".parse().unwrap()));

    let mut non_ascii_cookie_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: {ui_host_port}\r\nConnection: close\r\nCookie: note="
    )
    .into_bytes();
    non_ascii_cookie_req.push(0xff);
    non_ascii_cookie_req
        .extend_from_slice(format!("; codeden_token_{port}={TEST_TOKEN}\r\n\r\n").as_bytes());
    let non_ascii_cookie_resp = send_raw_http(port, &non_ascii_cookie_req).await;
    assert!(
        non_ascii_cookie_resp.starts_with("HTTP/1.1 200"),
        "expected 200 with non-ASCII sibling cookie, got: {non_ascii_cookie_resp}"
    );

    for bad_cookie_val in [
        b"bad\xc3\xa9".as_slice(),
        b"bad\\slash".as_slice(),
        b"bad\"quote".as_slice(),
        b"bad\ttab".as_slice(),
    ] {
        let mut invalid_first_req = format!(
            "GET /api/host/status HTTP/1.1\r\nHost: {ui_host_port}\r\nConnection: close\r\nCookie: codeden_token_{port}="
        )
        .into_bytes();
        invalid_first_req.extend_from_slice(bad_cookie_val);
        invalid_first_req
            .extend_from_slice(format!("; codeden_token_{port}={TEST_TOKEN}\r\n\r\n").as_bytes());
        let invalid_first_resp = send_raw_http(port, &invalid_first_req).await;
        assert!(
            invalid_first_resp.starts_with("HTTP/1.1 200"),
            "expected 200 when skipping invalid cookie {bad_cookie_val:?}, got: {invalid_first_resp}"
        );
    }

    let single_quote_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: {ui_host_port}\r\nConnection: close\r\nCookie: codeden_token_{port}=\"; codeden_token_{port}={TEST_TOKEN}\r\n\r\n"
    );
    let single_quote_resp = send_raw_http(port, single_quote_req.as_bytes()).await;
    assert!(
        single_quote_resp.starts_with("HTTP/1.1 401"),
        "expected 401 for single-quote cookie matching Hono, got: {single_quote_resp}"
    );

    assert_eq!(try_decode_uri_component("abc%FFxyz"), "abc%FFxyz");
    assert_eq!(try_decode_uri_component("a%20b%2Fc"), "a b/c");
    assert_eq!(
        strip_query_param("/cb", Some("%FF=1&v=%FF&token=abc"), "token"),
        "/cb?%EF%BF%BD=1&v=%EF%BF%BD"
    );

    let dup_host_ws_req = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: evil.example:8080\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    );
    let dup_host_ws_resp = send_raw_http(port, dup_host_ws_req.as_bytes()).await;
    assert!(
        dup_host_ws_resp.starts_with("HTTP/1.1 401"),
        "expected 401 (passing Host check via first Host) on WS upgrade, got: {dup_host_ws_resp}"
    );

    let dup_host_http_req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: evil.example:8080\r\nConnection: close\r\n\r\n"
    );
    let dup_host_http_resp = send_raw_http(port, dup_host_http_req.as_bytes()).await;
    assert!(
        dup_host_http_resp.starts_with("HTTP/1.1 403"),
        "expected 403 Forbidden host on HTTP duplicate Host, got: {dup_host_http_resp}"
    );

    let mut nel_cfg = test_config(0, HostMode::Normal);
    nel_cfg.token = format!("\u{0085}{TEST_TOKEN}");
    let nel_server = spawn_server(nel_cfg, None).await.expect("spawn NEL server");
    let nel_port = nel_server.port();

    let mut nel_latin1_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{nel_port}\r\nAuthorization: Bearer "
    )
    .into_bytes();
    nel_latin1_req.push(0x85);
    nel_latin1_req
        .extend_from_slice(format!("{TEST_TOKEN}\r\nConnection: close\r\n\r\n").as_bytes());
    let nel_latin1_resp = send_raw_http(nel_port, &nel_latin1_req).await;
    assert!(
        nel_latin1_resp.starts_with("HTTP/1.1 200"),
        "expected Bearer raw Latin-1 0x85 preserved to authenticate 200, got: {nel_latin1_resp}"
    );

    let nel_utf8_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{nel_port}\r\nAuthorization: Bearer \u{0085}{TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    let nel_utf8_resp = send_raw_http(nel_port, nel_utf8_req.as_bytes()).await;
    assert!(
        nel_utf8_resp.starts_with("HTTP/1.1 401"),
        "expected UTF-8 C2 85 to fail 401 under Latin-1 parity, got: {nel_utf8_resp}"
    );
    nel_server.shutdown().await;

    let mut nbsp_latin1_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer "
    )
    .into_bytes();
    nbsp_latin1_req.push(0xA0);
    nbsp_latin1_req.extend_from_slice(TEST_TOKEN.as_bytes());
    nbsp_latin1_req.push(0xA0);
    nbsp_latin1_req.extend_from_slice(b"\r\nConnection: close\r\n\r\n");
    let nbsp_latin1_resp = send_raw_http(port, &nbsp_latin1_req).await;
    assert!(
        nbsp_latin1_resp.starts_with("HTTP/1.1 200"),
        "expected raw Latin-1 0xA0 trimmed to authenticate 200, got: {nbsp_latin1_resp}"
    );

    let nbsp_utf8_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer \u{00A0}{TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    let nbsp_utf8_resp = send_raw_http(port, nbsp_utf8_req.as_bytes()).await;
    assert!(
        nbsp_utf8_resp.starts_with("HTTP/1.1 401"),
        "expected UTF-8 C2 A0 to fail 401 under Latin-1 parity, got: {nbsp_utf8_resp}"
    );

    let dup_auth_ws_req = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nAuthorization: Bearer bogus\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    );
    let dup_auth_ws_resp = send_raw_http(port, dup_auth_ws_req.as_bytes()).await;
    assert!(
        dup_auth_ws_resp.starts_with("HTTP/1.1 404"),
        "expected 404 (auth passed via first Authorization) on WS upgrade, got: {dup_auth_ws_resp}"
    );

    let dup_auth_http_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nAuthorization: Bearer bogus\r\nConnection: close\r\n\r\n"
    );
    let dup_auth_http_resp = send_raw_http(port, dup_auth_http_req.as_bytes()).await;
    assert!(
        dup_auth_http_resp.starts_with("HTTP/1.1 401"),
        "expected 401 on HTTP duplicate Authorization, got: {dup_auth_http_resp}"
    );

    for bad_host in [
        "localhost:not-a-port",
        "127.0.0.1:99999",
        "127.0.0.1:",
        "LOCALHOST:",
        "[::1]:",
    ] {
        let bad_host_req =
            format!("GET /api/health HTTP/1.1\r\nHost: {bad_host}\r\nConnection: close\r\n\r\n");
        let bad_host_resp = send_raw_http(port, bad_host_req.as_bytes()).await;
        let (head, body) = bad_host_resp
            .split_once("\r\n\r\n")
            .expect("CRLF terminator in 400 host response");
        assert!(
            head.starts_with("HTTP/1.1 400"),
            "expected 400 for invalid host {bad_host}, got: {bad_host_resp}"
        );
        assert!(body.is_empty(), "expected empty body for {bad_host}");
        assert!(
            !head
                .to_ascii_lowercase()
                .contains("content-security-policy:")
        );
    }

    for non_loopback_host in ["[0::1]", "[::ffff:127.0.0.1]:4317", "0X7F.1:4317"] {
        let req = format!(
            "GET /api/health HTTP/1.1\r\nHost: {non_loopback_host}\r\nConnection: close\r\n\r\n"
        );
        let resp = send_raw_http(port, req.as_bytes()).await;
        assert!(
            resp.starts_with("HTTP/1.1 403") && resp.contains("Forbidden host"),
            "expected 403 Forbidden host for {non_loopback_host}, got: {resp}"
        );
    }

    let http_missing_host = send_raw_http(port, b"GET /api/health HTTP/1.0\r\n\r\n").await;
    assert!(
        http_missing_host.starts_with("HTTP/1.0 403")
            && http_missing_host.contains("Forbidden host"),
        "expected HTTP/1.0 missing Host to reach 403 Forbidden host, got: {http_missing_host}"
    );

    let ws_missing_host = send_raw_http(
        port,
        b"GET /ws HTTP/1.0\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n",
    )
    .await;
    assert!(
        ws_missing_host.starts_with("HTTP/1.0 403"),
        "expected WS missing Host to reach 403 Forbidden host, got: {ws_missing_host}"
    );

    for (hdr, expected_status) in [("", "HTTP/1.1 400"), ("127.0.0.1:", "HTTP/1.1 400")] {
        let http_req =
            format!("GET /api/health HTTP/1.1\r\nHost: {hdr}\r\nConnection: close\r\n\r\n");
        let http_res = send_raw_http(port, http_req.as_bytes()).await;
        let (hh, hb) = http_res.split_once("\r\n\r\n").expect("CRLF");
        assert!(
            hh.starts_with(expected_status),
            "HTTP Host {hdr:?}: {http_res}"
        );
        assert!(hb.is_empty());

        let ws_req = format!(
            "GET /ws HTTP/1.1\r\nHost: {hdr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
        );
        let ws_res = send_raw_http(port, ws_req.as_bytes()).await;
        let (wh, wb) = ws_res.split_once("\r\n\r\n").expect("CRLF");
        assert!(wh.starts_with(expected_status), "WS Host {hdr:?}: {ws_res}");
        assert!(wb.is_empty());
    }

    let comma_host_resp = send_raw_http(
        port,
        b"GET /api/health HTTP/1.1\r\nHost: a,b\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(
        comma_host_resp.starts_with("HTTP/1.1 403") && comma_host_resp.contains("Forbidden host"),
        "expected 403 Forbidden host for Host: a,b, got: {comma_host_resp}"
    );

    let abs_form_req = format!(
        "GET http://127.0.0.1:{port}/api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let abs_form_resp = send_raw_http(port, abs_form_req.as_bytes()).await;
    assert!(
        abs_form_resp.starts_with("HTTP/1.1 200"),
        "expected 200 for absolute-form with valid Host, got: {abs_form_resp}"
    );

    let get_large_cl_req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 2097152\r\n\r\n"
    );
    let get_large_cl_resp = send_raw_http(port, get_large_cl_req.as_bytes()).await;
    assert!(
        get_large_cl_resp.starts_with("HTTP/1.1 200"),
        "expected 200 (not 413) for GET /api/health with Content-Length: 2097152, got: {get_large_cl_resp}"
    );

    let dup_host_ok_req = format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: evil.example\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    let dup_host_ok_resp = send_raw_http(port, dup_host_ok_req.as_bytes()).await;
    assert!(
        dup_host_ok_resp.starts_with("HTTP/1.1 200"),
        "expected 200 for Host 127.0.0.1:{port} + evil.example matching TS, got: {dup_host_ok_resp}"
    );
    assert!(
        dup_host_ok_resp
            .to_ascii_lowercase()
            .contains("connect-src 'self';"),
        "expected fallback connect-src 'self' CSP on joined Host, got: {dup_host_ok_resp}"
    );

    for (h1, h2) in [
        (format!("127.0.0.1:{port}"), "evil.example:8080".to_string()),
        ("127.0.0.1".to_string(), "evil.example".to_string()),
        ("evil.example".to_string(), format!("127.0.0.1:{port}")),
    ] {
        let dup_host_rej_req = format!(
            "GET /api/host/status HTTP/1.1\r\nHost: {h1}\r\nHost: {h2}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
        );
        let dup_host_rej_resp = send_raw_http(port, dup_host_rej_req.as_bytes()).await;
        assert!(
            dup_host_rej_resp.starts_with("HTTP/1.1 403"),
            "expected 403 for Host {h1} + {h2}, got: {dup_host_rej_resp}"
        );
        assert!(dup_host_rej_resp.contains("Forbidden host"));
    }

    let mut pct_ff_cfg = test_config(0, HostMode::Normal);
    pct_ff_cfg.token = format!("tok%FF_{TEST_TOKEN}");
    let pct_ff_server = spawn_server(pct_ff_cfg, None)
        .await
        .expect("spawn %FF server");
    let pct_ff_resp = send_http(
        pct_ff_server.port(),
        Method::GET,
        &format!("/api/host/status?token=tok%FF_{TEST_TOKEN}"),
        &[],
        None,
    )
    .await;
    assert_eq!(pct_ff_resp.status, 200);
    pct_ff_server.shutdown().await;

    let reply = send_http(port, Method::GET, "/api/host/status", &[], None).await;
    assert_eq!(reply.status, 401);
    assert_eq!(
        reply
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/json")
    );
    let csp = reply
        .headers
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .expect("csp header");
    assert!(csp.contains(&format!("ws://127.0.0.1:{port}")));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(
        serde_json::from_slice::<Value>(&reply.body).expect("parse 401 json"),
        json!({
            "error": {
                "code": "unauthorized",
                "message": "Missing or invalid token"
            }
        })
    );

    let bad_bearer = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer wrong-token")],
        None,
    )
    .await;
    assert_eq!(bad_bearer.status, 401);

    let ws_ticket_reply = send_http(port, Method::GET, "/ws?ticket=bogus", &[], None).await;
    assert_eq!(ws_ticket_reply.status, 401);
    assert_eq!(
        serde_json::from_slice::<Value>(&ws_ticket_reply.body).expect("parse ws 401 json"),
        json!({
            "error": {
                "code": "sign_in_required",
                "message": "Missing or invalid WebSocket ticket."
            }
        })
    );

    let cds_protected_unauth = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), "Bearer cds_fake")],
        None,
    )
    .await;
    assert_eq!(cds_protected_unauth.status, 401);

    let cds_public_health = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(AUTHORIZATION.as_str(), "Bearer cds_fake")],
        None,
    )
    .await;
    assert_eq!(cds_public_health.status, 200);

    let cds_bad_query_token = send_http(
        port,
        Method::GET,
        "/dashboard?token=wrong",
        &[(AUTHORIZATION.as_str(), "Bearer cds_expired")],
        None,
    )
    .await;
    assert_eq!(cds_bad_query_token.status, 401);
    assert_eq!(
        String::from_utf8_lossy(&cds_bad_query_token.body),
        "Invalid token"
    );

    let cds_html_unauth = send_http(
        port,
        Method::GET,
        "/dashboard",
        &[
            (AUTHORIZATION.as_str(), "Bearer cds_fake"),
            (ACCEPT.as_str(), "text/html"),
        ],
        None,
    )
    .await;
    assert_eq!(cds_html_unauth.status, 401);
    assert_eq!(
        cds_html_unauth
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/html; charset=UTF-8")
    );
    assert!(String::from_utf8_lossy(&cds_html_unauth.body).contains("AgentFlow is locked"));

    let encoded_cookie = format!("codeden_token_{port}=\"%30{}\"", &TEST_TOKEN[1..]);
    let quoted_cookie_auth = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (HOST.as_str(), &ui_host_port),
            (COOKIE.as_str(), &encoded_cookie),
        ],
        None,
    )
    .await;
    assert_eq!(quoted_cookie_auth.status, 200);

    let html_unauth = send_http(
        port,
        Method::GET,
        "/dashboard",
        &[(ACCEPT.as_str(), "text/html")],
        None,
    )
    .await;
    assert_eq!(html_unauth.status, 401);
    assert_eq!(
        html_unauth
            .headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("text/html; charset=UTF-8")
    );
    assert!(String::from_utf8_lossy(&html_unauth.body).contains("AgentFlow is locked"));

    let xff_forbidden = send_http(
        port,
        Method::GET,
        "/api/health",
        &[("x-forwarded-for", "1.2.3.4")],
        None,
    )
    .await;
    assert_eq!(xff_forbidden.status, 403);
    assert_eq!(
        String::from_utf8_lossy(&xff_forbidden.body),
        "Forbidden proxy header"
    );
    assert!(
        xff_forbidden
            .headers
            .contains_key("content-security-policy")
    );

    let bad_host = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(HOST.as_str(), "evil.example:8080")],
        None,
    )
    .await;
    assert_eq!(bad_host.status, 403);
    assert_eq!(String::from_utf8_lossy(&bad_host.body), "Forbidden host");

    let bad_origin = send_http(
        port,
        Method::GET,
        "/api/health",
        &[(ORIGIN.as_str(), "http://evil.example")],
        None,
    )
    .await;
    assert_eq!(bad_origin.status, 403);
    assert_eq!(
        String::from_utf8_lossy(&bad_origin.body),
        "Forbidden origin"
    );

    let cookie_on_127 = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(
            COOKIE.as_str(),
            &format!("codeden_token_{port}={TEST_TOKEN}"),
        )],
        None,
    )
    .await;
    assert_eq!(cookie_on_127.status, 401);

    let cookie_auth = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (HOST.as_str(), &ui_host_port),
            (
                COOKIE.as_str(),
                &format!("codeden_token_{port}={TEST_TOKEN}"),
            ),
        ],
        None,
    )
    .await;
    assert_eq!(cookie_auth.status, 200);

    let custom_origin = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
            (ORIGIN.as_str(), "http://localhost:5173"),
        ],
        None,
    )
    .await;
    assert_eq!(custom_origin.status, 200);

    let dup_same_origin_raw = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let dup_res = send_raw_http(port, dup_same_origin_raw.as_bytes()).await;
    assert!(dup_res.starts_with("HTTP/1.1 403"));
    assert!(dup_res.contains("Forbidden origin"));

    let non_ascii_origin_raw = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://\u{80}evil\r\nConnection: close\r\n\r\n"
    );
    let non_ascii_res = send_raw_http(port, non_ascii_origin_raw.as_bytes()).await;
    assert!(non_ascii_res.starts_with("HTTP/1.1 403"));
    assert!(non_ascii_res.contains("Forbidden origin"));

    let redirect_127_reply = send_http(
        port,
        Method::GET,
        &format!("/dashboard?foo=bar%20baz&token={TEST_TOKEN}"),
        &[],
        None,
    )
    .await;
    assert_eq!(redirect_127_reply.status, 302);
    assert!(redirect_127_reply.headers.get(SET_COOKIE).is_none());
    assert_eq!(
        redirect_127_reply
            .headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://{ui_host_port}/dashboard?foo=bar%20baz&token={TEST_TOKEN}").as_str())
    );
    assert_eq!(
        redirect_127_reply
            .headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );

    let redirect_reply = send_http(
        port,
        Method::GET,
        &format!("/dashboard?foo=bar%20baz&token={TEST_TOKEN}"),
        &[(HOST.as_str(), &ui_host_port)],
        None,
    )
    .await;
    assert_eq!(redirect_reply.status, 302);
    assert_eq!(
        redirect_reply
            .headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/dashboard?foo=bar+baz")
    );
    assert_eq!(
        redirect_reply
            .headers
            .get(SET_COOKIE)
            .and_then(|v| v.to_str().ok()),
        Some(
            format!("codeden_token_{port}={TEST_TOKEN}; Path=/; HttpOnly; SameSite=Strict")
                .as_str()
        )
    );
    assert_eq!(
        redirect_reply
            .headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );

    let dot_redirect = send_http(
        port,
        Method::GET,
        &format!("/folder/../?foo=bar%20baz&token={TEST_TOKEN}"),
        &[(HOST.as_str(), &ui_host_port)],
        None,
    )
    .await;
    assert_eq!(dot_redirect.status, 302);
    assert_eq!(
        dot_redirect
            .headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/?foo=bar+baz")
    );

    let cds_with_query_token = send_http(
        port,
        Method::GET,
        &format!("/?token={TEST_TOKEN}"),
        &[
            (HOST.as_str(), &ui_host_port),
            (AUTHORIZATION.as_str(), "Bearer cds_expired"),
        ],
        None,
    )
    .await;
    assert_eq!(cds_with_query_token.status, 302);
    assert_eq!(
        cds_with_query_token
            .headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/")
    );
    assert_eq!(
        cds_with_query_token
            .headers
            .get(SET_COOKIE)
            .and_then(|v| v.to_str().ok()),
        Some(
            format!("codeden_token_{port}={TEST_TOKEN}; Path=/; HttpOnly; SameSite=Strict")
                .as_str()
        )
    );

    let head_health = send_http(port, Method::HEAD, "/api/health", &[], None).await;
    assert_eq!(head_health.status, 200);
    assert!(!head_health.headers.contains_key(CONTENT_LENGTH));

    server.shutdown().await;
}

#[tokio::test]
async fn wave0_routes_boot_hold_and_resume_shutdown() {
    let normal_server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn normal server");
    let normal_resume = send_http(
        normal_server.port(),
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(normal_resume.status, 409);
    assert_eq!(
        serde_json::from_slice::<Value>(&normal_resume.body).expect("parse 409 normal resume"),
        json!({
            "error": {
                "code": "host_resume_forbidden",
                "message": "Host cannot resume from mode \"normal\""
            }
        })
    );
    normal_server.shutdown().await;

    let hold_server = spawn_server(test_config(0, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    let hold_port = hold_server.port();

    for path in [
        "/api/%73essions",
        "/api/foo/../%73essions",
        "/api/sessions/%FF/fork",
    ] {
        let reply = send_http(
            hold_port,
            Method::POST,
            path,
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(reply.status, 409, "expected 409 on {path}");
        assert_eq!(
            serde_json::from_slice::<Value>(&reply.body).expect("parse 409 boot-hold"),
            json!({
                "error": {
                    "code": "host_boot_hold",
                    "message": "Host is in boot-hold mode; resume the host before starting new work."
                }
            })
        );
    }

    let no_handler = send_http(
        hold_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(no_handler.status, 500);
    assert_eq!(
        serde_json::from_slice::<Value>(&no_handler.body).expect("parse 500 resume"),
        json!({
            "error": {
                "code": "host_resume_unavailable",
                "message": "Host resume handler is not configured"
            }
        })
    );

    let dot_allowed = send_http(
        hold_port,
        Method::POST,
        "/api/sessions/../bots/status",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(dot_allowed.status, 404);
    hold_server.shutdown().await;

    #[cfg(unix)]
    {
        let mut failing_cfg = test_config(0, HostMode::BootHold);
        failing_cfg.resume_cmd = Some("echo 'hostctl resume boom' >&2; exit 7".to_string());
        let fail_server = spawn_server(failing_cfg, None)
            .await
            .expect("spawn failing resume server");
        let fail_res = send_http(
            fail_server.port(),
            Method::POST,
            "/api/host/resume",
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(fail_res.status, 502);
        assert_eq!(
            serde_json::from_slice::<Value>(&fail_res.body).expect("parse 502 resume"),
            json!({
                "error": {
                    "code": "host_resume_failed",
                    "message": "Failed to invoke host resume helper: Command failed: /bin/sh -c echo 'hostctl resume boom' >&2; exit 7\nhostctl resume boom\n"
                }
            })
        );
        fail_server.shutdown().await;

        let mut quiet_fail_cfg = test_config(0, HostMode::BootHold);
        quiet_fail_cfg.resume_cmd = Some("exit 7".to_string());
        let quiet_fail_server = spawn_server(quiet_fail_cfg, None)
            .await
            .expect("spawn quiet failing resume server");
        let quiet_fail_res = send_http(
            quiet_fail_server.port(),
            Method::POST,
            "/api/host/resume",
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(quiet_fail_res.status, 502);
        assert_eq!(
            serde_json::from_slice::<Value>(&quiet_fail_res.body).expect("parse quiet 502"),
            json!({
                "error": {
                    "code": "host_resume_failed",
                    "message": "Failed to invoke host resume helper: Command failed: /bin/sh -c exit 7\n"
                }
            })
        );
        quiet_fail_server.shutdown().await;

        let mut early_close_cfg = test_config(0, HostMode::BootHold);
        let early_cmd = "echo early >&2; exec 2>&-; sleep 0.12; exit 7";
        early_close_cfg.resume_cmd = Some(early_cmd.to_string());
        let early_server = spawn_server(early_close_cfg, None)
            .await
            .expect("spawn early-close resume server");
        let early_res = send_http(
            early_server.port(),
            Method::POST,
            "/api/host/resume",
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(early_res.status, 502);
        assert_eq!(
            serde_json::from_slice::<Value>(&early_res.body).expect("parse early-close 502"),
            json!({
                "error": {
                    "code": "host_resume_failed",
                    "message": format!("Failed to invoke host resume helper: Command failed: /bin/sh -c {early_cmd}\nearly\n")
                }
            })
        );
        early_server.shutdown().await;

        let mut overflow_cfg = test_config(0, HostMode::BootHold);
        overflow_cfg.resume_cmd =
            Some("dd if=/dev/zero bs=1024 count=1100 2>/dev/null | tr '\\0' 'a' >&2".to_string());
        let overflow_server = spawn_server(overflow_cfg, None)
            .await
            .expect("spawn overflow resume server");
        let overflow_res = send_http(
            overflow_server.port(),
            Method::POST,
            "/api/host/resume",
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(overflow_res.status, 502);
        assert_eq!(
            serde_json::from_slice::<Value>(&overflow_res.body).expect("parse overflow 502"),
            json!({
                "error": {
                    "code": "host_resume_failed",
                    "message": "Failed to invoke host resume helper: stderr maxBuffer length exceeded"
                }
            })
        );
        overflow_server.shutdown().await;

        let mut stdout_overflow_cfg = test_config(0, HostMode::BootHold);
        stdout_overflow_cfg.resume_cmd =
            Some("dd if=/dev/zero bs=1024 count=1100 2>/dev/null | tr '\\0' 'a'".to_string());
        let stdout_overflow_server = spawn_server(stdout_overflow_cfg, None)
            .await
            .expect("spawn stdout overflow resume server");
        let stdout_overflow_res = send_http(
            stdout_overflow_server.port(),
            Method::POST,
            "/api/host/resume",
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert_eq!(stdout_overflow_res.status, 502);
        assert_eq!(
            serde_json::from_slice::<Value>(&stdout_overflow_res.body)
                .expect("parse stdout overflow 502"),
            json!({
                "error": {
                    "code": "host_resume_failed",
                    "message": "Failed to invoke host resume helper: stdout maxBuffer length exceeded"
                }
            })
        );
        stdout_overflow_server.shutdown().await;
    }

    let hook: ResumeHandler = Arc::new(|| {
        Box::pin(async {
            Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            })
        })
    });
    let hooked_server = spawn_server(test_config(0, HostMode::BootHold), Some(hook))
        .await
        .expect("spawn hooked boot-hold server");
    let hooked_port = hooked_server.port();

    let resume_ok = send_http(
        hooked_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(resume_ok.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&resume_ok.body).expect("parse resume ok"),
        json!({
            "ok": true,
            "mode": "normal",
            "restarting": true
        })
    );
    tokio::time::timeout(Duration::from_secs(2), hooked_server.wait())
        .await
        .expect("server shuts down cleanly after resume")
        .expect("server exit ok");

    #[cfg(unix)]
    {
        let token_path = temp_path("drop-tok", "txt");
        write_token_file(&token_path, &format!("{TEST_TOKEN}\n"));
        let mode_path = temp_path("drop-mode", "txt");
        std::fs::write(&mode_path, "boot-hold\n").expect("write drop mode file");
        let drop_lock_home = temp_path("drop-lock", "dir");
        let bin = env!("CARGO_BIN_EXE_af-desk-server");
        let mut drop_child = af_desk_server::git_env::command_std_without_git_env(bin)
            .args([
                "--port",
                "0",
                "--host",
                "127.0.0.1",
                "--token-file",
                token_path.to_str().unwrap(),
                "--headless-host",
                "--host-mode-file",
                mode_path.to_str().unwrap(),
                "--resume-cmd",
                "sleep 0.15",
                "--lock-home",
                drop_lock_home.to_str().unwrap(),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn disconnect resume binary");
        let drop_stdout = drop_child.stdout.take().expect("capture drop stdout");
        let mut drop_reader = BufReader::new(drop_stdout);
        let mut drop_ready = String::new();
        drop_reader
            .read_line(&mut drop_ready)
            .expect("read drop ready line");
        let drop_ready_json: Value =
            serde_json::from_str(drop_ready.trim()).expect("parse drop ready");
        let drop_port = drop_ready_json["port"].as_u64().expect("drop port") as u16;
        let mut client = TcpStream::connect(("127.0.0.1", drop_port))
            .await
            .expect("connect resume client");
        let raw_resume_head = format!(
            "POST /api/host/resume HTTP/1.1\r\nHost: 127.0.0.1:{drop_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nExpect: 100-continue\r\nContent-Length: 5\r\nConnection: close\r\n\r\n"
        );
        client
            .write_all(raw_resume_head.as_bytes())
            .await
            .expect("write resume head");
        client.flush().await.expect("flush resume head");
        let mut c100_buf = [0u8; 64];
        let mut c100_len = 0usize;
        while !expect_buf_contains(&c100_buf[..c100_len], b"HTTP/1.1 100 Continue\r\n\r\n") {
            let n = tokio::time::timeout(
                Duration::from_secs(2),
                client.read(&mut c100_buf[c100_len..]),
            )
            .await
            .expect("100 continue timeout in resume test")
            .expect("read 100 continue in resume test");
            assert!(n > 0);
            c100_len += n;
        }
        assert_eq!(&c100_buf[..c100_len], b"HTTP/1.1 100 Continue\r\n\r\n");
        client.write_all(b"hello").await.expect("write resume body");
        client.flush().await.expect("flush resume body");
        drop(client);
        let drop_deadline = Instant::now() + Duration::from_secs(5);
        let drop_status = loop {
            if let Some(status) = drop_child.try_wait().expect("poll drop binary") {
                break status;
            }
            assert!(
                Instant::now() < drop_deadline,
                "timed out waiting for disconnect resume exit"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(drop_status.code(), Some(0));
        assert!(!drop_lock_home.join("desk.server.lock").exists());
        let _ = std::fs::remove_file(token_path);
        let _ = std::fs::remove_file(mode_path);
        let _ = std::fs::remove_dir_all(&drop_lock_home);
    }

    let duplex_cfg = test_config(0, HostMode::BootHold);
    let duplex_lock_home = duplex_cfg.lock_home.clone();
    let duplex_hook: ResumeHandler = Arc::new(|| {
        Box::pin(async {
            tokio::time::sleep(Duration::from_millis(40)).await;
            Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            })
        })
    });
    let duplex_state = Arc::new(
        ServerState::from_config(duplex_cfg, 4317, Some(duplex_hook))
            .await
            .expect("build duplex server state"),
    );
    let mut deadline_rx = duplex_state.resume_deadline_tx.subscribe();
    let shutdown_rx = duplex_state.shutdown_tx.subscribe();
    let (mut client_half, server_half) = tokio::io::duplex(64);
    let conn_task = tokio::spawn(handle_connection(
        server_half,
        "127.0.0.1".parse().unwrap(),
        Arc::clone(&duplex_state),
        shutdown_rx,
    ));
    let duplex_req = format!(
        "POST /api/host/resume HTTP/1.1\r\nHost: 127.0.0.1:4317\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    client_half
        .write_all(duplex_req.as_bytes())
        .await
        .expect("write duplex resume");
    client_half.flush().await.expect("flush duplex resume");
    drop(client_half);
    tokio::time::timeout(Duration::from_secs(2), deadline_rx.changed())
        .await
        .expect("deadline notification timeout")
        .expect("deadline channel closed");
    assert!(deadline_rx.borrow().is_some());
    let _ = conn_task.await;
    duplex_state.release_lock();
    let _ = std::fs::remove_dir_all(&duplex_lock_home);

    #[cfg(unix)]
    {
        let partial_cmd = "printf 'partial-before-timeout\\n' >&2; sleep 5 & sleep 5";
        let partial_handler = command_resume_handler_with_budgets(
            partial_cmd.to_string(),
            Duration::from_millis(150),
            Duration::from_millis(200),
        );
        let partial_server =
            spawn_server(test_config(0, HostMode::BootHold), Some(partial_handler))
                .await
                .expect("spawn partial timeout server");
        let partial_started = Instant::now();
        let partial_res = send_http(
            partial_server.port(),
            Method::POST,
            "/api/host/resume",
            &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
            None,
        )
        .await;
        assert!(partial_started.elapsed() < Duration::from_secs(1));
        assert_eq!(partial_res.status, 502);
        let partial_json: Value =
            serde_json::from_slice(&partial_res.body).expect("parse partial 502");
        assert_eq!(partial_json["error"]["code"], json!("host_resume_failed"));
        assert_eq!(
            partial_json["error"]["message"],
            json!(format!(
                "Failed to invoke host resume helper: Command failed: /bin/sh -c {partial_cmd}\npartial-before-timeout\n"
            ))
        );
        partial_server.shutdown().await;
    }
}

#[derive(Debug)]
struct CapturedUpstreamRequest {
    method: String,
    uri: String,
    host: Option<String>,
    auth: Option<String>,
    origin: Option<String>,
    cookie: Option<String>,
    body: String,
}

async fn test_read_http_request(stream: &mut TcpStream) -> Option<(http::request::Parts, Vec<u8>)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head_text = std::str::from_utf8(&buf[..head_end - 4]).ok()?;
    let mut lines = head_text.split("\r\n");
    let req_line = lines.next()?;
    let mut req_parts = req_line.split_whitespace();
    let method: Method = req_parts.next()?.parse().ok()?;
    let uri: http::Uri = req_parts.next()?.parse().ok()?;
    let mut builder = Request::builder().method(method).uri(uri);
    let mut content_length = 0usize;
    let mut is_chunked = false;
    for line in lines {
        let (name, val) = line.split_once(':')?;
        let trimmed_val = val.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = trimmed_val.parse().unwrap_or(0);
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            && trimmed_val.to_ascii_lowercase().contains("chunked")
        {
            is_chunked = true;
        }
        builder = builder.header(name.trim(), trimmed_val);
    }
    let (parts, _) = builder.body(()).ok()?.into_parts();
    let mut rest = buf[head_end..].to_vec();
    let body = if is_chunked {
        let mut decoded = Vec::new();
        let mut cursor = 0usize;
        loop {
            while !rest[cursor..].windows(2).any(|w| w == b"\r\n") {
                let n = stream.read(&mut tmp).await.ok()?;
                if n == 0 {
                    return None;
                }
                rest.extend_from_slice(&tmp[..n]);
            }
            let crlf_rel = rest[cursor..].windows(2).position(|w| w == b"\r\n")?;
            let size_hex = std::str::from_utf8(&rest[cursor..cursor + crlf_rel]).ok()?;
            let chunk_len = usize::from_str_radix(size_hex.trim(), 16).ok()?;
            cursor += crlf_rel + 2;
            if chunk_len == 0 {
                while rest.len() < cursor + 2 {
                    let n = stream.read(&mut tmp).await.ok()?;
                    if n == 0 {
                        break;
                    }
                    rest.extend_from_slice(&tmp[..n]);
                }
                break;
            }
            while rest.len() < cursor + chunk_len + 2 {
                let n = stream.read(&mut tmp).await.ok()?;
                if n == 0 {
                    return None;
                }
                rest.extend_from_slice(&tmp[..n]);
            }
            decoded.extend_from_slice(&rest[cursor..cursor + chunk_len]);
            cursor += chunk_len + 2;
        }
        decoded
    } else {
        while rest.len() < content_length {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            rest.extend_from_slice(&tmp[..n]);
        }
        rest.truncate(content_length);
        rest
    };
    Some((parts, body))
}

async fn test_write_http_response(stream: &mut TcpStream, resp: Response<Full<Bytes>>) {
    let (parts, body) = resp.into_parts();
    let bytes = body.into_inner().unwrap_or_default();
    let reason = parts.status.canonical_reason().unwrap_or("");
    let mut out = format!("HTTP/1.1 {} {reason}\r\n", parts.status.as_u16()).into_bytes();
    for (name, val) in &parts.headers {
        out.extend_from_slice(name.as_str().as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(val.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(
        format!(
            "content-length: {}\r\nconnection: close\r\n\r\n",
            bytes.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(&bytes);
    let _ = stream.write_all(&out).await;
    let _ = stream.flush().await;
}

#[tokio::test]
async fn proxy_cds_token_only_multi_csp_ws_upgrade_and_shadow_log() {
    let captured: Arc<Mutex<Vec<CapturedUpstreamRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let sse_ack = Arc::new(Notify::new());
    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let captured_clone = Arc::clone(&captured);
    let sse_ack_clone = Arc::clone(&sse_ack);
    let upstream_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { continue; };
                    let cap = Arc::clone(&captured_clone);
                    let ev_ack = Arc::clone(&sse_ack_clone);
                    tokio::spawn(async move {
                        let Some((req_parts, body_bytes)) = test_read_http_request(&mut stream).await else { return; };

                        if req_parts.headers.get("upgrade").and_then(|v| v.to_str().ok()).is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
                            cap.lock().await.push(CapturedUpstreamRequest {
                                method: req_parts.method.to_string(),
                                uri: req_parts.uri.to_string(),
                                host: req_parts.headers.get(HOST).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                auth: req_parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                origin: req_parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                cookie: req_parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                                body: String::from_utf8_lossy(&body_bytes).into_owned(),
                            });
                            if req_parts.uri.to_string().contains("reject=1") {
                                let reject_resp = format!(
                                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: 17\r\nSet-Cookie: codeden_token_{upstream_port}=up-dup; Path=/\r\nSet-Cookie: codeden_token_other=keep; Path=/\r\n\r\n{{\"error\":\"nope\"}}\n"
                                );
                                let _ = stream.write_all(reject_resp.as_bytes()).await;
                                let _ = stream.flush().await;
                                return;
                            }
                            if req_parts.uri.to_string().contains("hints=1") {
                                let raw_103_101 = format!(
                                    "HTTP/1.1 103 Early Hints\r\nLink: </app.js>; rel=preload\r\n\r\nHTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSet-Cookie: codeden_token_{upstream_port}=up-dup; Path=/\r\n\r\n"
                                );
                                let _ = stream.write_all(raw_103_101.as_bytes()).await;
                                let _ = stream.flush().await;
                                let mut ping = [0u8; 7];
                                if stream.read_exact(&mut ping).await.is_ok() {
                                    let _ = stream.write_all(&ping).await;
                                    let _ = stream.flush().await;
                                }
                                return;
                            }
                            let raw_101 = format!(
                                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nContent-Security-Policy: default-src 'self'\r\nSet-Cookie: codeden_token_{upstream_port}=up-dup; Path=/\r\n\r\nhello-ws"
                            );
                            let _ = stream.write_all(raw_101.as_bytes()).await;
                            let _ = stream.flush().await;
                            let mut ping = [0u8; 7];
                            if stream.read_exact(&mut ping).await.is_ok() {
                                let _ = stream.write_all(&ping).await;
                                let _ = stream.flush().await;
                            }
                            return;
                        }

                        cap.lock().await.push(CapturedUpstreamRequest {
                            method: req_parts.method.to_string(),
                            uri: req_parts.uri.to_string(),
                            host: req_parts.headers.get(HOST).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            auth: req_parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            origin: req_parts.headers.get(ORIGIN).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            cookie: req_parts.headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(|s| s.to_string()),
                            body: String::from_utf8_lossy(&body_bytes).into_owned(),
                        });

                        let uri_str = req_parts.uri.to_string();
                        if uri_str == "/api/no-content" {
                            let resp = Response::builder()
                                .status(StatusCode::NO_CONTENT)
                                .body(Full::new(Bytes::new()))
                                .unwrap();
                            test_write_http_response(&mut stream, resp).await;
                            return;
                        }
                        if uri_str == "/api/head-check" {
                            let head_raw = b"HTTP/1.1 200 OK\r\nContent-Length: 42\r\n\r\n";
                            let _ = stream.write_all(head_raw).await;
                            let _ = stream.flush().await;
                            return;
                        }
                        if uri_str == "/api/events" {
                            let sse = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                            let _ = stream.write_all(sse.as_bytes()).await;
                            let ev1 = b"data: event1\n\n";
                            let ev2 = b"data: event2\n\n";
                            let chunk1 = format!("{:x}\r\n", ev1.len());
                            let chunk2 = format!("{:x}\r\n", ev2.len());
                            let _ = stream.write_all(chunk1.as_bytes()).await;
                            let _ = stream.write_all(ev1).await;
                            let _ = stream.write_all(b"\r\n").await;
                            let _ = stream.flush().await;
                            let _ = tokio::time::timeout(Duration::from_secs(3), ev_ack.notified()).await;
                            let _ = stream.write_all(chunk2.as_bytes()).await;
                            let _ = stream.write_all(ev2).await;
                            let _ = stream.write_all(b"\r\n0\r\n\r\n").await;
                            let _ = stream.flush().await;
                            return;
                        }
                        if uri_str == "/api/continue" {
                            let raw_100_200 = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            let _ = stream.write_all(raw_100_200).await;
                            let _ = stream.flush().await;
                            return;
                        }
                        if uri_str == "/api/non-utf8-csp" {
                            let non_utf8_csp = HeaderValue::from_bytes(b"default-src 'self' \xff").expect("non-utf8 header");
                            let resp = Response::builder()
                                .status(StatusCode::OK)
                                .header("content-security-policy", non_utf8_csp)
                                .body(Full::new(Bytes::from_static(b"ok")))
                                .unwrap();
                            test_write_http_response(&mut stream, resp).await;
                            return;
                        }

                        let upstream_host = format!("127.0.0.1:{upstream_port}");
                        let upstream_csp = ui_content_security_policy(Some(&upstream_host));
                        let encoded = serde_json::to_vec(&json!({ "proxied": true })).unwrap();
                        let resp = Response::builder()
                            .status(StatusCode::CREATED)
                            .header(CONTENT_TYPE, "application/json")
                            .header("content-security-policy", &upstream_csp)
                            .header("content-security-policy", format!("connect-src 'self' ws://{upstream_host}"))
                            .header(SET_COOKIE, format!("codeden_token_{upstream_port}=up-dup; Path=/"))
                            .header(SET_COOKIE, "other_cookie=keep; Path=/")
                            .body(Full::new(Bytes::from(encoded)))
                            .unwrap();
                        test_write_http_response(&mut stream, resp).await;
                    });
                }
            }
        }
    });

    let shadow_path = temp_path("shadow", "jsonl");
    let mut cfg = test_config(0, HostMode::BootHold);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.shadow_log = Some(shadow_path.clone());

    let server = spawn_server(cfg, None).await.expect("spawn proxy server");
    let port = server.port();
    let ui_host_port = format!("{}:{port}", server.ui_host());

    let cds_health = send_http(
        port,
        Method::GET,
        &format!("/api/health?token={TEST_TOKEN}"),
        &[(AUTHORIZATION.as_str(), "Bearer cds_mobile_session")],
        None,
    )
    .await;
    assert_eq!(cds_health.status, 201);

    let cds_post_health = send_http(
        port,
        Method::POST,
        &format!("/api/health?token={TEST_TOKEN}"),
        &[(AUTHORIZATION.as_str(), "Bearer cds_mobile_session")],
        None,
    )
    .await;
    assert_eq!(cds_post_health.status, 201);

    let token_only_api = send_http(
        port,
        Method::POST,
        &format!("/api/bots/status?limit=5&hub.verify_token=wa-sec&access_token=acc-1&refresh_token=ref-2&api_key=key-3&client_secret=sec-4&token={TEST_TOKEN}"),
        &[
            (HOST.as_str(), &ui_host_port),
            (AUTHORIZATION.as_str(), "Bearer wrong-stale-token"),
            ("x-signature-ed25519", "ed-sig"),
            ("x-webhook-signature", "wh-sig"),
            ("x-channel-token", "ch-tok"),
            ("x-telegram-bot-api-secret-token", "tg-sec"),
            ("x-hub-signature-256", "hub-256-val"),
            ("x-slack-signature", "sl-sig"),
            (ORIGIN.as_str(), &format!("http://{ui_host_port}")),
            (COOKIE.as_str(), &format!("codeden_token_{port}={TEST_TOKEN}; extra=1")),
            (CONTENT_TYPE.as_str(), "application/json"),
        ],
        Some(b"{\"password\":\"top-secret-pw\"}"),
    )
    .await;
    assert_eq!(token_only_api.status, 201);
    let set_cookies: Vec<&str> = token_only_api
        .headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert_eq!(set_cookies.len(), 2);
    assert!(set_cookies.contains(&"other_cookie=keep; Path=/"));
    assert!(
        set_cookies
            .iter()
            .filter(|c| c.starts_with("codeden_token_"))
            .count()
            == 1
    );
    let csp_headers: Vec<&str> = token_only_api
        .headers
        .get_all("content-security-policy")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert_eq!(csp_headers.len(), 2);
    assert!(
        csp_headers
            .iter()
            .all(|c| c.contains(&format!("ws://{ui_host_port}")))
    );
    assert!(
        csp_headers
            .iter()
            .all(|c| !c.contains(&format!("ws://127.0.0.1:{upstream_port}")))
    );

    let mut expect_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect expect");
    let expect_head = format!(
        "POST /api/bots/expect HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nExpect: 100-continue\r\nContent-Length: 5\r\nConnection: close\r\n\r\n"
    );
    expect_stream
        .write_all(expect_head.as_bytes())
        .await
        .expect("write expect head");
    expect_stream.flush().await.expect("flush expect head");
    let mut interim_buf = [0u8; 64];
    let mut interim_len = 0usize;
    while !expect_buf_contains(
        &interim_buf[..interim_len],
        b"HTTP/1.1 100 Continue\r\n\r\n",
    ) {
        let n = tokio::time::timeout(
            Duration::from_secs(2),
            expect_stream.read(&mut interim_buf[interim_len..]),
        )
        .await
        .expect("100 continue timeout")
        .expect("read 100 continue");
        assert!(n > 0);
        interim_len += n;
    }
    assert_eq!(
        &interim_buf[..interim_len],
        b"HTTP/1.1 100 Continue\r\n\r\n"
    );
    expect_stream
        .write_all(b"hello")
        .await
        .expect("write expect body");
    expect_stream.flush().await.expect("flush expect body");
    let mut expect_resp = Vec::new();
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        expect_stream.read_to_end(&mut expect_resp),
    )
    .await;
    assert!(String::from_utf8_lossy(&expect_resp).starts_with("HTTP/1.1 201"));

    let no_content = send_http(
        port,
        Method::GET,
        "/api/no-content",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(no_content.status, 204);
    assert!(no_content.body.is_empty());
    assert!(!no_content.headers.contains_key("transfer-encoding"));

    let head_check = send_http(
        port,
        Method::HEAD,
        "/api/head-check",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(head_check.status, 200);
    assert_eq!(
        head_check
            .headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()),
        Some("42")
    );
    assert!(head_check.body.is_empty());

    let nested_shadow_req = send_http(
        port,
        Method::GET,
        "/api/bots/status?redirect=https://example.test/cb?token=nested-sec1&enc=https%3A%2F%2Fexample.test%2Fcb%3Ftoken%3Dnested-pct-sec2&dbl=https%253A%252F%252Fexample.test%252Fcb%253Ftoken%253Dnested-dbl-sec6&user[token]=brk-sec7&token%C3%BC=uni-sec8&a=1,token=part-sec3,tail-sec4&comma=1,token=part-comma,tail100%25&redirect%3Dhttps%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DKEY_SEC=ignored&deep=a=1?b=1?c=1?d=1?e=1?f=1?g=1?h=1?i=1?token=depth8-sec5",
        &[
            (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
            (
                REFERER.as_str(),
                "http://127.0.0.1:4100/dashboard?token=REF_SEC&redirect=https://x/cb?token=NEST_REF",
            ),
        ],
        None,
    )
    .await;
    assert_eq!(nested_shadow_req.status, 201);

    let mut sse_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect sse");
    let sse_req = format!(
        "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    sse_stream
        .write_all(sse_req.as_bytes())
        .await
        .expect("write sse req");
    sse_stream.flush().await.expect("flush sse req");
    let mut sse_buf = Vec::new();
    let mut sse_tmp = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), sse_stream.read(&mut sse_tmp))
            .await
            .expect("sse event 1 timeout")
            .expect("read sse event 1");
        assert!(n > 0);
        sse_buf.extend_from_slice(&sse_tmp[..n]);
        if String::from_utf8_lossy(&sse_buf).contains("data: event1\n\n") {
            break;
        }
    }
    assert!(!String::from_utf8_lossy(&sse_buf).contains("event2"));
    sse_ack.notify_one();
    let _ =
        tokio::time::timeout(Duration::from_secs(2), sse_stream.read_to_end(&mut sse_buf)).await;
    assert!(String::from_utf8_lossy(&sse_buf).contains("data: event2\n\n"));

    let cont_reply = send_http(
        port,
        Method::GET,
        "/api/continue",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(cont_reply.status, 200);
    assert_eq!(&cont_reply.body, b"ok");

    let non_utf8_reply = send_http(
        port,
        Method::GET,
        "/api/non-utf8-csp",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(non_utf8_reply.status, 200);
    assert_eq!(
        non_utf8_reply
            .headers
            .get("content-security-policy")
            .map(|v| v.as_bytes()),
        Some(b"default-src 'self' \xff".as_slice())
    );

    let mut ws_hints_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws hints");
    let ws_hints_req = format!(
        "GET /ws?hints=1&token={TEST_TOKEN} HTTP/1.1\r\nHost: {ui_host_port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_hints_stream
        .write_all(ws_hints_req.as_bytes())
        .await
        .expect("write ws hints");
    ws_hints_stream.flush().await.expect("flush ws hints");
    let mut hints_buf = Vec::new();
    let mut hints_tmp = [0u8; 512];
    loop {
        let m = tokio::time::timeout(Duration::from_secs(2), ws_hints_stream.read(&mut hints_tmp))
            .await
            .expect("ws hints timeout")
            .expect("read ws hints");
        assert!(m > 0);
        hints_buf.extend_from_slice(&hints_tmp[..m]);
        let s = String::from_utf8_lossy(&hints_buf);
        if s.contains("HTTP/1.1 103 Early Hints")
            && s.contains("HTTP/1.1 101 Switching Protocols")
            && s.ends_with("\r\n\r\n")
        {
            break;
        }
    }
    let hints_text = String::from_utf8_lossy(&hints_buf);
    assert!(hints_text.starts_with("HTTP/1.1 103 Early Hints"));
    assert!(hints_text.contains("Link: </app.js>; rel=preload"));
    assert!(hints_text.contains("HTTP/1.1 101 Switching Protocols"));
    assert_eq!(hints_text.matches("codeden_token_").count(), 1);
    assert!(hints_text.contains(&format!("codeden_token_{port}={TEST_TOKEN}")));
    ws_hints_stream
        .write_all(b"hint-ok")
        .await
        .expect("write hint echo");
    ws_hints_stream.flush().await.expect("flush hint echo");
    let mut hint_echo = [0u8; 7];
    ws_hints_stream
        .read_exact(&mut hint_echo)
        .await
        .expect("read hint echo");
    assert_eq!(&hint_echo, b"hint-ok");
    drop(ws_hints_stream);

    let mut ws_reject_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws reject");
    let ws_reject_req = format!(
        "GET /ws?reject=1&token={TEST_TOKEN} HTTP/1.1\r\nHost: {ui_host_port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_reject_stream
        .write_all(ws_reject_req.as_bytes())
        .await
        .expect("write ws reject");
    ws_reject_stream.flush().await.expect("flush ws reject");
    let mut reject_buf = Vec::new();
    let read_res = tokio::time::timeout(
        Duration::from_secs(2),
        ws_reject_stream.read_to_end(&mut reject_buf),
    )
    .await;
    assert!(
        matches!(read_res, Ok(Ok(_))),
        "expected complete WS 403 read"
    );
    let header_end = reject_buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("ws 403 header terminator");
    let reject_head = std::str::from_utf8(&reject_buf[..header_end]).expect("utf8 403 headers");
    let reject_body = &reject_buf[header_end + 4..];
    assert!(reject_head.starts_with("HTTP/1.1 403"));
    assert!(reject_head.contains(&format!("codeden_token_{port}={TEST_TOKEN}")));
    assert!(reject_head.contains("codeden_token_other=keep; Path=/"));
    assert!(!reject_head.contains("up-dup"));
    assert_eq!(reject_body, b"{\"error\":\"nope\"}\n");
    drop(ws_reject_stream);

    let mut ws_ticket_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws ticket");
    let ws_ticket_req = format!(
        "GET /ws?ticket=ws-ticket-1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_ticket_stream
        .write_all(ws_ticket_req.as_bytes())
        .await
        .expect("write ws ticket req");
    ws_ticket_stream.flush().await.expect("flush ws ticket req");
    let mut ticket_buf = Vec::new();
    let mut ticket_tmp = [0u8; 512];
    loop {
        let m = ws_ticket_stream
            .read(&mut ticket_tmp)
            .await
            .expect("read ws ticket handshake");
        assert!(m > 0);
        ticket_buf.extend_from_slice(&ticket_tmp[..m]);
        if let Some(pos) = ticket_buf.windows(4).position(|w| w == b"\r\n\r\n")
            && ticket_buf.len() >= pos + 4 + 8
        {
            break;
        }
    }
    assert!(String::from_utf8_lossy(&ticket_buf).starts_with("HTTP/1.1 101"));
    drop(ws_ticket_stream);

    let mut ws_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws");
    let ws_req = format!(
        "GET /ws?token={TEST_TOKEN} HTTP/1.1\r\nHost: {ui_host_port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nContent-Length: 7\r\n\r\nws-init"
    );
    ws_stream
        .write_all(ws_req.as_bytes())
        .await
        .expect("write ws req");
    ws_stream.flush().await.expect("flush ws req");
    let mut ws_buf = Vec::new();
    let mut tmp = [0u8; 512];
    loop {
        let m = ws_stream.read(&mut tmp).await.expect("read ws handshake");
        assert!(m > 0);
        ws_buf.extend_from_slice(&tmp[..m]);
        if let Some(pos) = ws_buf.windows(4).position(|w| w == b"\r\n\r\n")
            && ws_buf.len() >= pos + 4 + 8
        {
            break;
        }
    }
    let ws_text = String::from_utf8_lossy(&ws_buf);
    assert!(ws_text.starts_with("HTTP/1.1 101"));
    assert!(
        !ws_text
            .to_ascii_lowercase()
            .contains("content-security-policy")
    );
    assert!(ws_text.contains(&format!("codeden_token_{port}={TEST_TOKEN}")));
    assert!(!ws_text.contains("up-dup"));
    ws_stream
        .write_all(b"ping-ok")
        .await
        .expect("write ws data");
    ws_stream.flush().await.expect("flush ws data");
    let mut echo = [0u8; 7];
    ws_stream.read_exact(&mut echo).await.expect("read ws echo");
    assert_eq!(&echo, b"ping-ok");
    drop(ws_stream);

    let rec = captured.lock().await;
    let expected_upstream_host = format!("127.0.0.1:{upstream_port}");
    assert_eq!(rec[0].method, "GET");
    assert_eq!(rec[0].uri, "/api/health");
    assert_eq!(
        rec[0].host.as_deref(),
        Some(expected_upstream_host.as_str())
    );
    assert_eq!(rec[0].auth.as_deref(), Some("Bearer cds_mobile_session"));
    assert!(rec[0].origin.is_none());
    assert!(rec[0].cookie.is_none());
    assert_eq!(rec[1].method, "POST");
    assert_eq!(rec[1].uri, "/api/health");
    assert_eq!(
        rec[1].host.as_deref(),
        Some(expected_upstream_host.as_str())
    );
    assert_eq!(rec[1].auth.as_deref(), Some("Bearer cds_mobile_session"));
    assert_eq!(
        rec[2].uri,
        format!(
            "/api/bots/status?limit=5&hub.verify_token=wa-sec&access_token=acc-1&refresh_token=ref-2&api_key=key-3&client_secret=sec-4&token={TEST_TOKEN}"
        )
    );
    assert_eq!(rec[2].host.as_deref(), Some(ui_host_port.as_str()));
    assert_eq!(rec[2].auth.as_deref(), Some("Bearer wrong-stale-token"));
    assert_eq!(
        rec[2].origin.as_deref(),
        Some(format!("http://{ui_host_port}").as_str())
    );
    assert_eq!(
        rec[2].cookie.as_deref(),
        Some(format!("codeden_token_{upstream_port}={TEST_TOKEN}; extra=1").as_str())
    );
    assert_eq!(rec[2].body, "{\"password\":\"top-secret-pw\"}");
    let expect_capture = rec
        .iter()
        .find(|r| r.uri == "/api/bots/expect")
        .expect("expect capture");
    assert_eq!(expect_capture.body, "hello");
    let ticket_capture = rec
        .iter()
        .find(|r| r.uri == "/ws?ticket=ws-ticket-1")
        .expect("ws ticket capture");
    assert_eq!(
        ticket_capture.host.as_deref(),
        Some(expected_upstream_host.as_str())
    );
    let ws_capture = rec
        .iter()
        .find(|r| r.uri == format!("/ws?token={TEST_TOKEN}"))
        .expect("ws capture");
    assert_eq!(ws_capture.host.as_deref(), Some(ui_host_port.as_str()));
    assert!(ws_capture.auth.is_none());
    assert_eq!(ws_capture.body, "ws-init");
    drop(rec);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&shadow_path)
            .expect("shadow metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let raw_log = std::fs::read_to_string(&shadow_path).expect("read shadow log");
    assert!(!raw_log.contains(TEST_TOKEN));
    assert!(!raw_log.contains("cds_mobile_session"));
    assert!(!raw_log.contains("wrong-stale-token"));
    assert!(!raw_log.contains("wa-sec"));
    assert!(!raw_log.contains("acc-1"));
    assert!(!raw_log.contains("ref-2"));
    assert!(!raw_log.contains("key-3"));
    assert!(!raw_log.contains("sec-4"));
    assert!(!raw_log.contains("ed-sig"));
    assert!(!raw_log.contains("wh-sig"));
    assert!(!raw_log.contains("ch-tok"));
    assert!(!raw_log.contains("tg-sec"));
    assert!(!raw_log.contains("hub-256-val"));
    assert!(!raw_log.contains("sl-sig"));
    assert!(!raw_log.contains("top-secret-pw"));
    assert!(!raw_log.contains("nested-sec1"));
    assert!(!raw_log.contains("nested-pct-sec2"));
    assert!(!raw_log.contains("nested-dbl-sec6"));
    assert!(!raw_log.contains("brk-sec7"));
    assert!(!raw_log.contains("uni-sec8"));
    assert!(!raw_log.contains("part-sec3"));
    assert!(!raw_log.contains("tail-sec4"));
    assert!(!raw_log.contains("part-comma"));
    assert!(!raw_log.contains("tail100"));
    assert!(!raw_log.contains("KEY_SEC"));
    assert!(!raw_log.contains("REF_SEC"));
    assert!(!raw_log.contains("NEST_REF"));
    assert!(!raw_log.contains("depth8-sec5"));
    let lines: Vec<&str> = raw_log.lines().collect();
    assert_eq!(lines.len(), 11);
    let first: Value = serde_json::from_str(lines[0]).expect("parse first shadow log");
    assert_eq!(
        first["path"],
        json!(
            "/api/bots/status?limit=5&hub.verify_token=[REDACTED]&access_token=[REDACTED]&refresh_token=[REDACTED]&api_key=[REDACTED]&client_secret=[REDACTED]&token=[REDACTED]"
        )
    );
    assert_eq!(first["headers"]["x-signature-ed25519"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-webhook-signature"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-channel-token"], json!("[REDACTED]"));
    assert_eq!(
        first["headers"]["x-telegram-bot-api-secret-token"],
        json!("[REDACTED]")
    );
    assert_eq!(first["headers"]["x-hub-signature-256"], json!("[REDACTED]"));
    assert_eq!(first["headers"]["x-slack-signature"], json!("[REDACTED]"));
    assert_eq!(
        first["bodySha256"],
        json!(sha256_hex(b"{\"password\":\"top-secret-pw\"}"))
    );
    assert_eq!(
        first["bodyBytes"],
        json!(b"{\"password\":\"top-secret-pw\"}".len())
    );
    assert!(first.get("body").is_none());

    let _ = std::fs::remove_file(&shadow_path);
    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;

    let dead_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind closed port");
    let dead_port = dead_listener.local_addr().expect("dead addr").port();
    drop(dead_listener);
    let mut dead_cfg = test_config(0, HostMode::Normal);
    dead_cfg.legacy_upstream = Some(format!("http://127.0.0.1:{dead_port}"));
    let dead_server = spawn_server(dead_cfg, None)
        .await
        .expect("spawn dead ws proxy");
    let dead_srv_port = dead_server.port();
    let dead_ui_host_port = format!("{}:{dead_srv_port}", dead_server.ui_host());
    let ws_502_raw = format!(
        "GET /ws?token={TEST_TOKEN} HTTP/1.1\r\nHost: {dead_ui_host_port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    let ws_502_res = send_raw_http(dead_srv_port, ws_502_raw.as_bytes()).await;
    assert!(ws_502_res.starts_with("HTTP/1.1 502"));
    assert!(ws_502_res.contains(&format!("codeden_token_{dead_srv_port}={TEST_TOKEN}")));
    dead_server.shutdown().await;

    let host_cases = [
        None,
        Some(HeaderValue::from_static("")),
        Some(HeaderValue::from_bytes(b"\xff").expect("non-utf8 host")),
    ];
    for bad_host_val in host_cases {
        let target =
            UpstreamTarget::parse(&format!("http://127.0.0.1:{dead_port}")).expect("parse target");
        let mut builder = Request::builder().method(Method::GET).uri("/ws");
        if let Some(host_val) = bad_host_val {
            builder = builder.header(HOST, host_val);
        }
        let (parts, _) = builder.body(()).unwrap().into_parts();
        let (resp, _tunnel) = forward_websocket_upgrade(
            &target,
            &parts,
            Bytes::new(),
            None,
            WsUpgradeOpts {
                rust_port: dead_srv_port,
                csp_host: None,
                strip_token: false,
                rust_set_cookie: Some("codeden_token_x=abc; Path=/"),
                pre_response_1xx: None,
            },
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert!(
            resp.headers()
                .get_all(SET_COOKIE)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .any(|s| s == "codeden_token_x=abc; Path=/")
        );
    }
}

fn expect_buf_contains(buf: &[u8], needle: &[u8]) -> bool {
    buf.windows(needle.len()).any(|w| w == needle)
}

#[tokio::test]
async fn body_limits_dot_resolved_and_framing_guards() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let big_payload = vec![b'a'; 1_048_577];
    let unauth_big = send_http(
        port,
        Method::POST,
        "/api/bots/status",
        &[],
        Some(&big_payload),
    )
    .await;
    assert_eq!(unauth_big.status, 401);

    let auth_big = send_http(
        port,
        Method::POST,
        "/api/bots/status",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(&big_payload),
    )
    .await;
    assert_eq!(auth_big.status, 413);
    assert_eq!(
        serde_json::from_slice::<Value>(&auth_big.body).expect("parse 413"),
        json!({
            "error": {
                "code": "payload_too_large",
                "message": "Request body exceeds maximum size of 1048576 bytes"
            }
        })
    );

    let session_attachment_ok = send_http(
        port,
        Method::POST,
        "/api/sessions",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(&big_payload),
    )
    .await;
    assert_eq!(session_attachment_ok.status, 404);

    let stt_via_dot = send_http(
        port,
        Method::POST,
        "/api/x/../stt",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(&big_payload),
    )
    .await;
    assert_eq!(stt_via_dot.status, 404);

    let encoded_sessions = send_http(
        port,
        Method::POST,
        "/api/%73essions",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(&big_payload),
    )
    .await;
    assert_eq!(encoded_sessions.status, 413);

    let ws_big_body_raw = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nContent-Length: 67108865\r\n\r\n"
    );
    let ws_big_res = send_raw_http(port, ws_big_body_raw.as_bytes()).await;
    assert!(ws_big_res.starts_with("HTTP/1.1 413"));
    assert!(
        !ws_big_res
            .to_ascii_lowercase()
            .contains("content-security-policy")
    );

    let bad_te_raw = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: gzip\r\nConnection: close\r\n\r\n"
    );
    assert!(
        send_raw_http(port, bad_te_raw.as_bytes())
            .await
            .starts_with("HTTP/1.1 400")
    );

    let empty_te = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: \r\nConnection: close\r\n\r\n"
    );
    assert!(
        send_raw_http(port, empty_te.as_bytes())
            .await
            .starts_with("HTTP/1.1 400")
    );

    let plus_cl = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: +5\r\nConnection: close\r\n\r\nhello"
    );
    assert!(
        send_raw_http(port, plus_cl.as_bytes())
            .await
            .starts_with("HTTP/1.1 400")
    );

    let conflicting_cl_raw = format!(
        "POST /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: 5\r\nContent-Length: 6\r\nConnection: close\r\n\r\nhello"
    );
    assert!(
        send_raw_http(port, conflicting_cl_raw.as_bytes())
            .await
            .starts_with("HTTP/1.1 400")
    );

    let ws_bad_framing = format!(
        "GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nContent-Length: +5\r\n\r\nhello"
    );
    let ws_bad_res = send_raw_http(port, ws_bad_framing.as_bytes()).await;
    assert!(ws_bad_res.starts_with("HTTP/1.1 400"));
    assert!(
        !ws_bad_res
            .to_ascii_lowercase()
            .contains("content-security-policy")
    );

    server.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn cli_prints_ready_json_locks_home_and_exits_zero_on_resume() {
    let token_path = temp_path("cli-tok", "txt");
    write_token_file(&token_path, &format!("{TEST_TOKEN}\n"));
    let mode_path = temp_path("cli-mode", "txt");
    std::fs::write(&mode_path, "boot-hold\n").expect("write mode file");
    let lock_home = temp_path("cli-lock", "dir");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = af_desk_server::git_env::command_std_without_git_env(bin)
        .args([
            "--port",
            "0",
            "--host",
            "127.0.0.1",
            "--token-file",
            token_path.to_str().unwrap(),
            "--version",
            "0.7.10-cli",
            "--headless-host",
            "--host-mode-file",
            mode_path.to_str().unwrap(),
            "--instance-id",
            "cli-inst-1",
            "--resume-cmd",
            "true",
            "--lock-home",
            lock_home.to_str().unwrap(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server binary");

    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader
        .read_line(&mut ready_line)
        .expect("read ready line from stdout");

    let ready_json: Value = serde_json::from_str(ready_line.trim()).expect("parse ready json");
    let bound_port = ready_json["port"].as_u64().expect("port number") as u16;
    assert_eq!(ready_json["ready"], json!(true));
    assert_eq!(
        ready_json["url"],
        json!(format!("http://127.0.0.1:{bound_port}"))
    );
    let ui_host = ready_json["uiHost"].as_str().expect("uiHost string");
    assert!(ui_host.ends_with(".localhost"));
    assert_eq!(
        ready_json["uiUrl"],
        json!(format!("http://{ui_host}:{bound_port}"))
    );
    assert!(lock_home.join("desk.server.lock").exists());

    let resume_reply = send_http(
        bound_port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(resume_reply.status, 200);

    let exit_status = child.wait().expect("wait for server exit");
    assert!(exit_status.success(), "expected exit 0, got {exit_status}");
    assert!(!lock_home.join("desk.server.lock").exists());

    #[cfg(unix)]
    {
        let term_lock_home = temp_path("cli-term-lock", "dir");
        let mut term_child = af_desk_server::git_env::command_std_without_git_env(bin)
            .args([
                "--port",
                "0",
                "--host",
                "127.0.0.1",
                "--token-file",
                token_path.to_str().unwrap(),
                "--lock-home",
                term_lock_home.to_str().unwrap(),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server for sigterm");
        let term_stdout = term_child.stdout.take().expect("capture term stdout");
        let mut term_reader = BufReader::new(term_stdout);
        let mut term_ready = String::new();
        term_reader
            .read_line(&mut term_ready)
            .expect("read term ready line");
        assert!(term_lock_home.join("desk.server.lock").exists());

        let term_status = Command::new("/bin/kill")
            .args(["-TERM", &term_child.id().to_string()])
            .status()
            .expect("send sigterm");
        assert!(term_status.success());

        let term_exit = term_child.wait().expect("wait for sigterm exit");
        assert!(
            term_exit.success(),
            "expected exit 0 on SIGTERM, got {term_exit}"
        );
        assert!(!term_lock_home.join("desk.server.lock").exists());
        let _ = std::fs::remove_dir_all(term_lock_home);
    }

    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_file(mode_path);
    let _ = std::fs::remove_dir_all(lock_home);
}

#[tokio::test]
async fn query_token_sets_uri_encoded_cookie_and_authenticates_non_unreserved_token() {
    let raw_token = "tok%20with%25pct_0123456789abcdef";
    let mut cfg = test_config(0, HostMode::Normal);
    cfg.token = raw_token.to_string();
    let handle = spawn_server(cfg, None).await.expect("spawn server");
    let port = handle.port();
    let ui_host_port = format!("{}:{port}", handle.ui_host());

    let query_val = encode_uri_component(raw_token);
    let redirect_127 = send_http(
        port,
        Method::GET,
        &format!("/?token={query_val}"),
        &[],
        None,
    )
    .await;
    assert_eq!(redirect_127.status, 302);
    assert!(redirect_127.headers.get(SET_COOKIE).is_none());
    assert_eq!(
        redirect_127
            .headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://{ui_host_port}/?token={query_val}").as_str())
    );

    let login_res = send_http(
        port,
        Method::GET,
        &format!("/?token={query_val}"),
        &[(HOST.as_str(), &ui_host_port)],
        None,
    )
    .await;
    assert_eq!(login_res.status, 302);
    let set_cookie = login_res
        .headers
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie header")
        .to_string();
    let expected_prefix = format!("codeden_token_{port}={};", encode_uri_component(raw_token));
    assert!(
        set_cookie.starts_with(&expected_prefix),
        "unexpected set-cookie: {set_cookie}"
    );
    let cookie_pair = set_cookie.split(';').next().expect("cookie pair");

    let refused_on_127 = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(COOKIE.as_str(), cookie_pair)],
        None,
    )
    .await;
    assert_eq!(refused_on_127.status, 401);

    let authed_status = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (HOST.as_str(), &ui_host_port),
            (COOKIE.as_str(), cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(authed_status.status, 200);
}

#[tokio::test]
async fn sse_downstream_abort_closes_upstream_within_500ms() {
    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock sse upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (eof_tx, eof_rx) = oneshot::channel::<std::io::Result<usize>>();

    let upstream_task = tokio::spawn(async move {
        let (mut up_stream, _) = upstream_listener.accept().await.expect("accept upstream");
        let mut req_buf = vec![0u8; 4096];
        let mut filled = 0usize;
        loop {
            let n = up_stream
                .read(&mut req_buf[filled..])
                .await
                .expect("read upstream req");
            if n == 0 {
                break;
            }
            filled += n;
            if req_buf[..filled].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        up_stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\ndata: hello\n\n",
            )
            .await
            .expect("write initial sse frame");
        up_stream.flush().await.expect("flush initial sse frame");

        let mut sink = [0u8; 64];
        loop {
            let read_res = up_stream.read(&mut sink).await;
            match read_res {
                Ok(n) if n > 0 => {}
                other => {
                    let _ = eof_tx.send(other);
                    break;
                }
            }
        }
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None).await.expect("spawn server");
    let port = server.port();

    let mut client = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect sse client");
    let req = format!(
        "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\n\r\n"
    );
    client
        .write_all(req.as_bytes())
        .await
        .expect("write sse req");
    client.flush().await.expect("flush sse req");

    let mut resp_buf = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), client.read(&mut chunk))
            .await
            .expect("initial sse timeout")
            .expect("read initial sse");
        assert!(n > 0);
        resp_buf.extend_from_slice(&chunk[..n]);
        if String::from_utf8_lossy(&resp_buf).contains("data: hello\n\n") {
            break;
        }
    }

    drop(client);

    let eof_res = tokio::time::timeout(Duration::from_millis(500), eof_rx)
        .await
        .expect("upstream SSE socket did not close within 500ms after downstream abort")
        .expect("eof channel dropped unexpectedly");
    assert!(
        matches!(eof_res, Ok(0)),
        "expected clean upstream EOF Ok(0), got {eof_res:?}"
    );

    server.shutdown().await;
    let _ = upstream_task.await;
}

#[tokio::test]
async fn proxy_preserves_explicit_csp_with_upgrade_and_translates_session_cookie() {
    #[derive(Clone, Debug)]
    struct ReqSnap {
        path: String,
        upgrade: Option<String>,
        connection: Option<String>,
        auth: Option<String>,
        cookie: Option<String>,
    }

    let seen_reqs = Arc::new(Mutex::new(Vec::<ReqSnap>::new()));
    let seen_reqs_srv = Arc::clone(&seen_reqs);

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let seen_reqs_conn = Arc::clone(&seen_reqs_srv);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let head_text = String::from_utf8_lossy(&buf);
                        let mut lines = head_text.lines();
                        let path = lines
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("")
                            .to_string();
                        let find_hdr = |target: &str| -> Option<String> {
                            head_text.lines().find_map(|line| {
                                let (name, val) = line.split_once(':')?;
                                name.trim()
                                    .eq_ignore_ascii_case(target)
                                    .then(|| val.trim().to_string())
                            })
                        };
                        let snap = ReqSnap {
                            path: path.clone(),
                            upgrade: find_hdr("upgrade"),
                            connection: find_hdr("connection"),
                            auth: find_hdr("authorization"),
                            cookie: find_hdr("cookie"),
                        };
                        seen_reqs_conn.lock().await.push(snap.clone());
                        let resp = if path == "/api/remote-image" {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Security-Policy: default-src 'none'; sandbox\r\nSet-Cookie: codeden_session_{upstream_port}=; Max-Age=0; Path=/\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                            )
                        } else if path == "/api/sessions" && snap.upgrade.is_some() {
                            let body = "{\"error\":{\"code\":\"mobile_scope_denied\",\"message\":\"Only the primary event WebSocket is reachable for mobile sessions.\"}}";
                            format!(
                                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                        } else {
                            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nno-csp".to_string()
                        };
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.flush().await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None).await.expect("spawn server");
    let port = server.port();

    let empty_upgrade_health =
        send_http(port, Method::GET, "/api/health", &[("upgrade", "")], None).await;
    assert_eq!(empty_upgrade_health.status, 200);
    assert_eq!(
        empty_upgrade_health
            .headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some(ui_content_security_policy(Some(&format!("127.0.0.1:{port}"))).as_str())
    );

    let no_csp_res = send_http(
        port,
        Method::GET,
        "/api/no-csp",
        &[
            ("connection", "x-hop-test"),
            ("upgrade", "h2c"),
            (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
        ],
        None,
    )
    .await;
    assert_eq!(no_csp_res.status, 200);
    assert!(
        no_csp_res.headers.get("content-security-policy").is_none(),
        "unexpected synthesized CSP on Upgrade: h2c response: {:?}",
        no_csp_res.headers.get("content-security-policy")
    );

    let res = send_http(
        port,
        Method::GET,
        "/api/remote-image",
        &[
            (HOST.as_str(), &format!("{}:{port}", server.ui_host())),
            ("upgrade", "h2c"),
            (
                COOKIE.as_str(),
                &format!("codeden_token_{port}={TEST_TOKEN}; codeden_session_{port}=abc"),
            ),
        ],
        None,
    )
    .await;
    assert_eq!(res.status, 200);
    assert_eq!(
        res.headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some("default-src 'none'; sandbox")
    );
    let set_cookie_vals: Vec<&str> = res
        .headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert!(
        set_cookie_vals.contains(&format!("codeden_session_{port}=; Max-Age=0; Path=/").as_str()),
        "missing translated session cookie in {set_cookie_vals:?}"
    );

    let cds_upgrade_res = send_http(
        port,
        Method::GET,
        "/api/sessions",
        &[
            ("upgrade", "h2c"),
            (AUTHORIZATION.as_str(), "Bearer cds_mobile_token"),
        ],
        None,
    )
    .await;
    assert_eq!(cds_upgrade_res.status, 403);
    let cds_json: Value =
        serde_json::from_slice(&cds_upgrade_res.body).expect("parse mobile scope 403 json");
    assert_eq!(
        cds_json,
        json!({
            "error": {
                "code": "mobile_scope_denied",
                "message": "Only the primary event WebSocket is reachable for mobile sessions."
            }
        })
    );

    let snaps = seen_reqs.lock().await;
    assert_eq!(snaps.len(), 3);
    assert_eq!(snaps[0].path, "/api/no-csp");
    assert_eq!(snaps[0].upgrade.as_deref(), Some("h2c"));
    assert!(snaps[0].connection.is_none());
    assert_eq!(snaps[1].path, "/api/remote-image");
    assert_eq!(snaps[1].upgrade.as_deref(), Some("h2c"));
    assert_eq!(
        snaps[1].cookie.as_deref(),
        Some(
            format!(
                "codeden_token_{upstream_port}={TEST_TOKEN}; codeden_session_{upstream_port}=abc"
            )
            .as_str()
        )
    );
    assert_eq!(snaps[2].path, "/api/sessions");
    assert_eq!(snaps[2].upgrade.as_deref(), Some("h2c"));
    assert_eq!(snaps[2].auth.as_deref(), Some("Bearer cds_mobile_token"));
    drop(snaps);

    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn strangler_config_rejects_resume_cmd_with_legacy_upstream() {
    let token_path = temp_path("strangler-cfg-tok", "txt");
    std::fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600))
            .expect("chmod token");
    }
    let cfg_lock_home = temp_path("strangler-cfg-lock", "dir");

    let err = Config::from_args(vec![
        "af-desk-server".into(),
        "--port".into(),
        "0".into(),
        "--token-file".into(),
        token_path.display().to_string(),
        "--legacy-upstream".into(),
        "http://127.0.0.1:4000".into(),
        "--resume-cmd".into(),
        "true".into(),
        "--lock-home".into(),
        cfg_lock_home.display().to_string(),
    ])
    .expect_err("reject legacy-upstream + resume-cmd");
    assert!(matches!(err, ConfigError::ResumeCmdWithLegacyUpstream));

    let mut cfg_cmd = test_config(0, HostMode::BootHold);
    cfg_cmd.legacy_upstream = Some("http://127.0.0.1:4000".to_string());
    cfg_cmd.resume_cmd = Some("true".to_string());
    let cmd_err = spawn_server(cfg_cmd, None)
        .await
        .err()
        .expect("spawn_server rejects legacy_upstream + resume_cmd");
    assert!(
        cmd_err
            .to_string()
            .contains("--resume-cmd cannot be combined with --legacy-upstream")
    );

    let mut cfg_hook = test_config(0, HostMode::BootHold);
    cfg_hook.legacy_upstream = Some("http://127.0.0.1:4000".to_string());
    let hook: ResumeHandler = Arc::new(|| {
        Box::pin(async {
            Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            })
        })
    });
    let hook_err = spawn_server(cfg_hook, Some(hook))
        .await
        .err()
        .expect("spawn_server rejects legacy_upstream + resume_handler");
    assert!(
        hook_err
            .to_string()
            .contains("--resume-cmd cannot be combined with --legacy-upstream")
    );

    let _ = std::fs::remove_file(token_path);
    let _ = std::fs::remove_dir_all(cfg_lock_home);
}

#[tokio::test]
async fn strangler_host_resume_proxies_to_upstream_flips_mode_and_exits() {
    let resume_calls = Arc::new(AtomicU64::new(0));
    let resume_calls_srv = Arc::clone(&resume_calls);

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock strangler upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let calls = Arc::clone(&resume_calls_srv);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let seq = calls.fetch_add(1, Ordering::SeqCst) + 1;
                        let (status, body) = match seq {
                            1 => (
                                "409 Conflict",
                                "{\"error\":{\"code\":\"host_resume_forbidden\",\"message\":\"Host cannot resume from mode \\\"normal\\\"\"}}",
                            ),
                            2 => (
                                "502 Bad Gateway",
                                "{\"error\":{\"code\":\"host_resume_failed\",\"message\":\"upstream failed\"}}",
                            ),
                            _ => (
                                "200 OK",
                                "{\"ok\":true,\"mode\":\"normal\",\"restarting\":true}",
                            ),
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.flush().await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut cfg = test_config(0, HostMode::BootHold);
    cfg.headless_host = true;
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.resume_cmd = None;
    let server = spawn_server(cfg, None)
        .await
        .expect("spawn strangler server");
    let port = server.port();
    assert_eq!(server.current_host_mode(), HostMode::BootHold);

    let blocked_start = send_http(
        port,
        Method::POST,
        "/api/sessions",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(b"{}"),
    )
    .await;
    assert_eq!(blocked_start.status, 409);

    let first_resume = send_http(
        port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(first_resume.status, 409);
    assert_eq!(
        serde_json::from_slice::<Value>(&first_resume.body).expect("parse 409 resume"),
        json!({
            "error": {
                "code": "host_resume_forbidden",
                "message": "Host cannot resume from mode \"normal\""
            }
        })
    );
    assert_eq!(server.current_host_mode(), HostMode::BootHold);
    let status_after_409 = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(status_after_409.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&status_after_409.body).expect("status json")["mode"],
        json!("boot-hold")
    );
    let still_blocked = send_http(
        port,
        Method::POST,
        "/api/sessions",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        Some(b"{}"),
    )
    .await;
    assert_eq!(still_blocked.status, 409);

    let second_resume = send_http(
        port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(second_resume.status, 502);
    assert_eq!(server.current_host_mode(), HostMode::BootHold);
    let status_after_502 = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(status_after_502.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&status_after_502.body).expect("status json")["mode"],
        json!("boot-hold")
    );

    let third_resume = send_http(
        port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer cds_mobile_owner")],
        None,
    )
    .await;
    assert_eq!(third_resume.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&third_resume.body).expect("parse 200 resume"),
        json!({
            "ok": true,
            "mode": "normal",
            "restarting": true
        })
    );
    assert_eq!(server.current_host_mode(), HostMode::Normal);

    tokio::time::timeout(Duration::from_secs(2), server.wait())
        .await
        .expect("strangler server exit timeout")
        .expect("strangler server exit clean");

    assert_eq!(resume_calls.load(Ordering::SeqCst), 3);
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn strangler_streamed_resume_200_still_arms_shutdown_and_flips_mode() {
    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stalled streamed resume upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let Ok((mut stream, _)) = upstream_listener.accept().await else {
            return;
        };
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            let Ok(n) = stream.read(&mut tmp).await else {
                return;
            };
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head_and_chunk = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\na\r\ndata: ok\n\n\r\n";
        let _ = stream.write_all(head_and_chunk).await;
        let _ = stream.flush().await;
        let _ = (&mut up_rx).await;
    });

    let mut cfg = test_config(0, HostMode::BootHold);
    cfg.headless_host = true;
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.resume_cmd = None;
    let server = spawn_server(cfg, None)
        .await
        .expect("spawn strangler server");
    let port = server.port();

    let mut client = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect resume client");
    let req = format!(
        "POST /api/host/resume HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\n\r\n"
    );
    client
        .write_all(req.as_bytes())
        .await
        .expect("write resume req");
    client.flush().await.expect("flush resume req");

    let mut resp_buf = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), client.read(&mut chunk))
            .await
            .expect("initial streamed resume chunk timeout")
            .expect("read streamed resume chunk");
        assert!(n > 0);
        resp_buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&resp_buf);
        if text.starts_with("HTTP/1.1 200 OK") && text.contains("data: ok\n\n") {
            break;
        }
    }
    assert_eq!(server.current_host_mode(), HostMode::Normal);

    let wait_res = tokio::time::timeout(Duration::from_secs(4), server.wait())
        .await
        .expect("stalled streamed resume did not shut down within 4s");
    assert!(
        matches!(wait_res, Ok(())),
        "unexpected server exit: {wait_res:?}"
    );

    drop(client);
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn duplicate_and_empty_upgrade_header_csp_parity() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let send_raw = |raw: String| async move {
        let mut s = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect raw");
        s.write_all(raw.as_bytes()).await.expect("write raw");
        s.flush().await.expect("flush raw");
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await;
        String::from_utf8_lossy(&buf).into_owned()
    };

    let assert_unauthorized_json = |raw: &str, expect_csp: bool| {
        let (head, body) = raw
            .split_once("\r\n\r\n")
            .expect("split 401 HTTP response headers and body");
        assert!(
            head.starts_with("HTTP/1.1 401 "),
            "unexpected status: {head}"
        );
        let has_csp = head
            .to_ascii_lowercase()
            .contains("content-security-policy:");
        assert_eq!(has_csp, expect_csp, "unexpected CSP presence in: {head}");
        let parsed: Value = serde_json::from_str(body).expect("parse 401 error json");
        assert_eq!(parsed["error"]["code"], json!("unauthorized"));
    };

    let single_empty_bad = send_raw(format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade:\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert_unauthorized_json(&single_empty_bad, true);

    let single_ws_bad = send_raw(format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade:   \r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert_unauthorized_json(&single_ws_bad, true);

    let dup_empty_bad = send_raw(format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade:\r\nUpgrade:\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert_unauthorized_json(&dup_empty_bad, false);

    let dup_empty_ok = send_raw(format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade:\r\nUpgrade:\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert!(dup_empty_ok.starts_with("HTTP/1.1 200 "));
    assert!(
        !dup_empty_ok
            .to_ascii_lowercase()
            .contains("content-security-policy:"),
        "unexpected CSP on duplicate empty Upgrade + 200: {dup_empty_ok}"
    );

    server.shutdown().await;
}

#[tokio::test]
async fn proxy_rewrites_loopback_host_and_bounds_csp_authority() {
    assert_eq!(
        rewrite_host_for_upstream("127.0.0.1:4100", 4100, 4200),
        "127.0.0.1:4200"
    );
    assert_eq!(
        rewrite_host_for_upstream("LOCALHOST:4100", 4100, 4200),
        "LOCALHOST:4200"
    );
    assert_eq!(
        rewrite_host_for_upstream("[::1]:4100", 4100, 4200),
        "[::1]:4200"
    );
    assert_eq!(
        rewrite_host_for_upstream("10.0.2.2:4100", 4100, 4200),
        "10.0.2.2:4200"
    );
    assert_eq!(
        rewrite_host_for_upstream("example.com:4100", 4100, 4200),
        "example.com:4100"
    );
    assert_eq!(
        rewrite_host_for_upstream("127.0.0.1:41000", 4100, 4200),
        "127.0.0.1:41000"
    );
    assert_eq!(
        rewrite_host_for_upstream("localhost", 4100, 4200),
        "localhost"
    );
    assert_eq!(
        rewrite_host_for_upstream("127.0.0.1", 80, 4317),
        "127.0.0.1:4317"
    );
    assert_eq!(
        rewrite_host_for_upstream("localhost", 80, 4317),
        "localhost:4317"
    );
    assert_eq!(
        rewrite_host_for_upstream("LOCALHOST", 80, 4317),
        "LOCALHOST:4317"
    );
    assert_eq!(rewrite_host_for_upstream("[::1]", 80, 4317), "[::1]:4317");
    assert_eq!(
        rewrite_host_for_upstream("10.0.2.2", 80, 4317),
        "10.0.2.2:4317"
    );
    assert_eq!(
        rewrite_host_for_upstream("example.com", 80, 4317),
        "example.com"
    );
    assert_eq!(rewrite_host_for_upstream("127.0.0.1", 80, 80), "127.0.0.1");
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://10.0.2.2:4100", 4100, 4200),
        "http://10.0.2.2:4200"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://127.0.0.1", 80, 4317),
        "http://127.0.0.1:4317"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://localhost", 80, 4317),
        "http://localhost:4317"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://LOCALHOST", 80, 4317),
        "http://LOCALHOST:4317"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://[::1]", 80, 4317),
        "http://[::1]:4317"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://10.0.2.2", 80, 4317),
        "http://10.0.2.2:4317"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://example.com", 80, 4317),
        "http://example.com"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://127.0.0.1", 80, 80),
        "http://127.0.0.1"
    );
    assert_eq!(
        af_desk_server::proxy::rewrite_origin_for_upstream("http://127.0.0.1", 4100, 4317),
        "http://127.0.0.1"
    );

    assert_eq!(
        rewrite_csp_host(
            "connect-src 'self' https://example.test/ws://127.0.0.1:300 xws://127.0.0.1:300 ws://127.0.0.1:3001 ws://127.0.0.1:3000 ws://127.0.0.1:300",
            "127.0.0.1:300",
            Some("127.0.0.1:3001"),
        ),
        "connect-src 'self' https://example.test/ws://127.0.0.1:300 xws://127.0.0.1:300 ws://127.0.0.1:3001 ws://127.0.0.1:3000 ws://127.0.0.1:3001"
    );

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct SeenReq {
        path: String,
        host: Option<String>,
        origin: Option<String>,
    }

    let seen_reqs = Arc::new(Mutex::new(Vec::<SeenReq>::new()));
    let seen_reqs_srv = Arc::clone(&seen_reqs);

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind host rewrite upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let reqs_conn = Arc::clone(&seen_reqs_srv);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let head_text = String::from_utf8_lossy(&buf);
                        let req_path = head_text
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("")
                            .to_string();
                        let find_hdr = |target: &str| -> Option<String> {
                            head_text.lines().find_map(|line| {
                                let (name, val) = line.split_once(':')?;
                                name.trim()
                                    .eq_ignore_ascii_case(target)
                                    .then(|| val.trim().to_string())
                            })
                        };
                        let host_hdr = find_hdr("host");
                        let origin_hdr = find_hdr("origin");
                        reqs_conn.lock().await.push(SeenReq {
                            path: req_path.clone(),
                            host: host_hdr.clone(),
                            origin: origin_hdr,
                        });
                        if req_path == "/ws?reject_csp=1" {
                            let body = "forbidden";
                            let resp = format!(
                                "HTTP/1.1 403 Forbidden\r\nContent-Security-Policy: default-src 'self'; connect-src 'self' ws://localhost:{upstream_port} wss://localhost:{upstream_port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.flush().await;
                        } else if req_path.starts_with("/ws") {
                            let _ = stream
                                .write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n")
                                .await;
                            let _ = stream.flush().await;
                        } else if req_path == "/api/prefix-test" {
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Security-Policy: connect-src 'self' https://example.test/ws://127.0.0.1:{upstream_port} ws://127.0.0.1:{upstream_port} ws://127.0.0.1:{upstream_port}0\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.flush().await;
                        } else {
                            let csp_authority = host_hdr.unwrap_or_else(|| format!("127.0.0.1:{upstream_port}"));
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Security-Policy: connect-src 'self' ws://{csp_authority}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.flush().await;
                        }
                    });
                }
            }
        }
        join.abort_all();
    });

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test server");
    let port = listener.local_addr().expect("local addr").port();
    let mut cfg = test_config(port, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    cfg.allowed_origins = vec![format!("http://10.0.2.2:{port}")];
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("build server state"),
    );
    let (srv_shutdown_tx, srv_shutdown_rx) = tokio::sync::watch::channel(false);
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        let mut rx = srv_shutdown_rx.clone();
        loop {
            tokio::select! {
                _ = rx.changed() => {
                    if *rx.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    let Ok((stream, addr)) = accepted else { break; };
                    let conn_state = Arc::clone(&srv_state);
                    let conn_rx = srv_shutdown_rx.clone();
                    join.spawn(async move {
                        handle_connection(stream, addr.ip(), conn_state, conn_rx).await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let send_raw = |raw: String| async move {
        let mut s = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        s.write_all(raw.as_bytes()).await.expect("write");
        s.flush().await.expect("flush");
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await;
        String::from_utf8_lossy(&buf).into_owned()
    };

    let localhost_resp = send_raw(format!(
        "GET /api/custom HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert!(localhost_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(
        localhost_resp.contains(&format!("ws://localhost:{port}")),
        "expected back-translated localhost CSP in: {localhost_resp}"
    );
    assert!(!localhost_resp.contains(&format!("ws://localhost:{upstream_port}")));

    let ipv6_resp = send_raw(format!(
        "GET /api/custom HTTP/1.1\r\nHost: [::1]:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert!(ipv6_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(
        ipv6_resp.contains(&format!("ws://[::1]:{port}")),
        "expected back-translated [::1] CSP in: {ipv6_resp}"
    );

    let emu_resp = send_raw(format!(
        "GET /api/custom HTTP/1.1\r\nHost: 10.0.2.2:{port}\r\nOrigin: http://10.0.2.2:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert!(emu_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(
        emu_resp.contains(&format!("ws://10.0.2.2:{port}")),
        "expected back-translated 10.0.2.2 CSP in: {emu_resp}"
    );

    let prefix_resp = send_raw(format!(
        "GET /api/prefix-test HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    ))
    .await;
    assert!(prefix_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(
        prefix_resp.contains(&format!(
            "connect-src 'self' https://example.test/ws://127.0.0.1:{upstream_port} ws://127.0.0.1:{port} ws://127.0.0.1:{upstream_port}0"
        )),
        "expected boundary-safe CSP port rewrite in: {prefix_resp}"
    );

    let ws_reject_resp = send_raw(format!(
        "GET /ws?reject_csp=1 HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    ))
    .await;
    assert!(ws_reject_resp.starts_with("HTTP/1.1 403 Forbidden"));
    assert!(
        ws_reject_resp.contains(&format!("ws://localhost:{port} wss://localhost:{port}")),
        "expected non-101 WS CSP rewrite for localhost in: {ws_reject_resp}"
    );
    assert!(!ws_reject_resp.contains(&upstream_port.to_string()));

    for (ws_host, opt_origin) in [
        (format!("localhost:{port}"), None),
        (format!("[::1]:{port}"), None),
        (
            format!("10.0.2.2:{port}"),
            Some(format!("http://10.0.2.2:{port}")),
        ),
    ] {
        let mut ws = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect ws");
        let origin_line = match opt_origin {
            Some(orig) => format!("Origin: {orig}\r\n"),
            None => String::new(),
        };
        let ws_req = format!(
            "GET /ws HTTP/1.1\r\nHost: {ws_host}\r\n{origin_line}Authorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
        );
        ws.write_all(ws_req.as_bytes()).await.expect("write ws");
        ws.flush().await.expect("flush ws");
        let mut ws_buf = [0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(2), ws.read(&mut ws_buf))
            .await
            .expect("ws timeout")
            .expect("ws read");
        assert!(String::from_utf8_lossy(&ws_buf[..n]).starts_with("HTTP/1.1 101"));
    }

    let recorded = seen_reqs.lock().await;
    assert_eq!(
        *recorded,
        vec![
            SeenReq {
                path: "/api/custom".to_string(),
                host: Some(format!("localhost:{upstream_port}")),
                origin: None,
            },
            SeenReq {
                path: "/api/custom".to_string(),
                host: Some(format!("[::1]:{upstream_port}")),
                origin: None,
            },
            SeenReq {
                path: "/api/custom".to_string(),
                host: Some(format!("10.0.2.2:{upstream_port}")),
                origin: Some(format!("http://10.0.2.2:{upstream_port}")),
            },
            SeenReq {
                path: "/api/prefix-test".to_string(),
                host: Some(format!("127.0.0.1:{upstream_port}")),
                origin: None,
            },
            SeenReq {
                path: "/ws?reject_csp=1".to_string(),
                host: Some(format!("localhost:{upstream_port}")),
                origin: None,
            },
            SeenReq {
                path: "/ws".to_string(),
                host: Some(format!("localhost:{upstream_port}")),
                origin: None,
            },
            SeenReq {
                path: "/ws".to_string(),
                host: Some(format!("[::1]:{upstream_port}")),
                origin: None,
            },
            SeenReq {
                path: "/ws".to_string(),
                host: Some(format!("10.0.2.2:{upstream_port}")),
                origin: Some(format!("http://10.0.2.2:{upstream_port}")),
            },
        ]
    );
    drop(recorded);

    let _ = srv_shutdown_tx.send(true);
    let _ = srv_task.await;
    state.release_lock();
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn proxy_only_cds_large_body_reaches_upstream_before_body_limit() {
    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind cds large body upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        tokio::select! {
            _ = &mut up_rx => {}
            accepted = upstream_listener.accept() => {
                if let Ok((mut stream, _)) = accepted {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    while buf.len() < 1_572_864 {
                        let Ok(n) = stream.read(&mut tmp).await else { break; };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = "{\"error\":{\"code\":\"mobile_scope_denied\",\"message\":\"Only the primary event WebSocket is reachable for mobile sessions.\"}}";
                    let resp = format!(
                        "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.flush().await;
                }
            }
        }
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None).await.expect("spawn server");
    let port = server.port();

    let large_body = vec![b'x'; 1_572_864];
    let resp = send_http(
        port,
        Method::POST,
        "/api/host/resume",
        &[(AUTHORIZATION.as_str(), "Bearer cds_readonly")],
        Some(&large_body),
    )
    .await;
    assert_eq!(resp.status, 403);
    let json_body: Value = serde_json::from_slice(&resp.body).expect("parse 403 json");
    assert_eq!(json_body["error"]["code"], json!("mobile_scope_denied"));

    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn duplicate_authorization_headers_rejected_like_hono() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = server.port();

    let send_raw = |raw: String| async move {
        let mut s = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect raw");
        s.write_all(raw.as_bytes()).await.expect("write raw");
        s.flush().await.expect("flush raw");
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await;
        String::from_utf8_lossy(&buf).into_owned()
    };

    let dup_auth_with_cookie = send_raw(format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nAuthorization: Bearer extra\r\nCookie: codeden_token_{port}={TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    ))
    .await;
    let (auth_head, auth_body) = dup_auth_with_cookie
        .split_once("\r\n\r\n")
        .expect("split 401 response");
    assert!(
        auth_head.starts_with("HTTP/1.1 401 "),
        "expected 401 on duplicate Authorization + valid Cookie: {auth_head}"
    );
    let auth_json: Value = serde_json::from_str(auth_body).expect("parse 401 json");
    assert_eq!(auth_json["error"]["code"], json!("unauthorized"));

    let multi_accept_401 = send_raw(format!(
        "GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
    ))
    .await;
    let (acc_head, acc_body) = multi_accept_401
        .split_once("\r\n\r\n")
        .expect("split multi-accept 401 response");
    assert!(
        acc_head.starts_with("HTTP/1.1 401 "),
        "expected 401 on multi-accept: {acc_head}"
    );
    assert!(
        acc_head
            .to_ascii_lowercase()
            .contains("content-type: text/html"),
        "expected HTML lock page content-type in: {acc_head}"
    );
    assert!(acc_body.contains("AgentFlow is locked"));

    let mut non_ascii_req =
        format!("GET /api/host/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n").into_bytes();
    non_ascii_req.extend_from_slice(b"Accept: text/html; x=\xff\r\nConnection: close\r\n\r\n");
    let mut s = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect non-ascii accept");
    s.write_all(&non_ascii_req)
        .await
        .expect("write non-ascii accept");
    s.flush().await.expect("flush non-ascii accept");
    let mut non_ascii_buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut non_ascii_buf)).await;
    let non_ascii_resp = String::from_utf8_lossy(&non_ascii_buf);
    let (na_head, na_body) = non_ascii_resp
        .split_once("\r\n\r\n")
        .expect("split non-ascii accept 401");
    assert!(
        na_head.starts_with("HTTP/1.1 401 "),
        "expected 401: {na_head}"
    );
    assert!(
        na_head
            .to_ascii_lowercase()
            .contains("content-type: text/html"),
        "expected HTML lock page on non-ascii Accept in: {na_head}"
    );
    assert!(na_body.contains("AgentFlow is locked"));

    server.shutdown().await;
}

#[tokio::test]
async fn query_token_only_does_not_inject_bearer_on_mobile_pair() {
    #[derive(Clone, Debug)]
    struct PairReq {
        uri: String,
        auth: Option<String>,
        cookie: Option<String>,
    }

    let seen = Arc::new(Mutex::new(None::<PairReq>));
    let seen_srv = Arc::clone(&seen);

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mobile-pair upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        tokio::select! {
            _ = &mut up_rx => {}
            accepted = upstream_listener.accept() => {
                if let Ok((mut stream, _)) = accepted {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    loop {
                        let Ok(n) = stream.read(&mut tmp).await else { return; };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let head_text = String::from_utf8_lossy(&buf);
                    let uri = head_text
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("")
                        .to_string();
                    let find_hdr = |target: &str| -> Option<String> {
                        head_text.lines().find_map(|line| {
                            let (name, val) = line.split_once(':')?;
                            name.trim()
                                .eq_ignore_ascii_case(target)
                                .then(|| val.trim().to_string())
                        })
                    };
                    *seen_srv.lock().await = Some(PairReq {
                        uri,
                        auth: find_hdr("authorization"),
                        cookie: find_hdr("cookie"),
                    });
                    let body = "{\"error\":{\"code\":\"unauthorized\",\"message\":\"Local owner authentication is required.\"}}";
                    let resp = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nSet-Cookie: codeden_token_{upstream_port}=up-dup; Path=/\r\nSet-Cookie: other_cookie=keep; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.flush().await;
                }
            }
        }
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None).await.expect("spawn server");
    let port = server.port();

    let resp = send_http(
        port,
        Method::POST,
        &format!("/api/network/mobile-pair?token={TEST_TOKEN}"),
        &[(CONTENT_TYPE.as_str(), "application/json")],
        Some(b"{}"),
    )
    .await;
    assert_eq!(resp.status, 401);
    let parsed: Value = serde_json::from_slice(&resp.body).expect("parse 401 json");
    assert_eq!(
        parsed,
        json!({
            "error": {
                "code": "unauthorized",
                "message": "Local owner authentication is required."
            }
        })
    );
    let set_cookies: Vec<&str> = resp
        .headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    assert_eq!(set_cookies.len(), 2);
    assert!(set_cookies.contains(&"other_cookie=keep; Path=/"));
    assert_eq!(
        set_cookies
            .iter()
            .filter(|c| c.starts_with(&format!("codeden_token_{port}=")))
            .count(),
        1
    );
    assert!(
        !set_cookies
            .iter()
            .any(|c| c.contains(&format!("codeden_token_{upstream_port}=")))
    );

    let captured = seen
        .lock()
        .await
        .clone()
        .expect("captured mobile-pair request");
    assert_eq!(
        captured.uri,
        format!("/api/network/mobile-pair?token={TEST_TOKEN}")
    );
    assert!(captured.auth.is_none());
    assert!(captured.cookie.is_none());

    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn proxy_restores_access_control_allow_origin_across_http_and_ws() {
    use af_desk_server::proxy::rewrite_origin_for_upstream;

    assert_eq!(
        rewrite_origin_for_upstream("http://127.0.0.1:4200", 4200, 4100),
        "http://127.0.0.1:4100"
    );
    assert_eq!(
        rewrite_origin_for_upstream("http://localhost:4200", 4200, 4100),
        "http://localhost:4100"
    );
    assert_eq!(
        rewrite_origin_for_upstream("http://LOCALHOST:4200", 4200, 4100),
        "http://LOCALHOST:4100"
    );
    assert_eq!(
        rewrite_origin_for_upstream("http://[::1]:4200", 4200, 4100),
        "http://[::1]:4100"
    );
    assert_eq!(
        rewrite_origin_for_upstream("http://10.0.2.2:4200", 4200, 4100),
        "http://10.0.2.2:4100"
    );
    assert_eq!(
        rewrite_origin_for_upstream("http://127.0.0.1:42000", 4200, 4100),
        "http://127.0.0.1:42000"
    );
    assert_eq!(
        rewrite_origin_for_upstream("https://example.test", 4200, 4100),
        "https://example.test"
    );

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind cors upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let head_text = String::from_utf8_lossy(&buf);
                        let path = head_text
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("");
                        let (status, acao, body) = match path {
                            "/api/cors-127" => (
                                "200 OK",
                                format!("http://127.0.0.1:{upstream_port}"),
                                "ok",
                            ),
                            "/api/cors-localhost" => (
                                "200 OK",
                                format!("http://LOCALHOST:{upstream_port}"),
                                "ok",
                            ),
                            "/api/cors-10" => (
                                "200 OK",
                                format!("http://10.0.2.2:{upstream_port}"),
                                "ok",
                            ),
                            "/api/cors-ext" => (
                                "200 OK",
                                "https://example.test".to_string(),
                                "ok",
                            ),
                            "/api/cors-101" => {
                                let resp = format!(
                                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: h2c\r\nContent-Security-Policy: default-src 'self'\r\nAccess-Control-Allow-Origin: http://LOCALHOST:{upstream_port}\r\nConnection: close\r\n\r\n"
                                );
                                let _ = stream.write_all(resp.as_bytes()).await;
                                let _ = stream.flush().await;
                                return;
                            }
                            "/ws?cors_101=1" => {
                                let resp = format!(
                                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nAccess-Control-Allow-Origin: http://LOCALHOST:{upstream_port}\r\n\r\n"
                                );
                                let _ = stream.write_all(resp.as_bytes()).await;
                                let _ = stream.flush().await;
                                return;
                            }
                            _ => (
                                "403 Forbidden",
                                format!("http://10.0.2.2:{upstream_port}"),
                                "nope",
                            ),
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nAccess-Control-Allow-Origin: {acao}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.flush().await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None).await.expect("spawn cors server");
    let port = server.port();

    let r_127 = send_http(
        port,
        Method::GET,
        "/api/cors-127",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(r_127.status, 200);
    assert_eq!(
        r_127
            .headers
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://127.0.0.1:{port}").as_str())
    );

    let r_loc = send_http(
        port,
        Method::GET,
        "/api/cors-localhost",
        &[
            ("upgrade", "h2c"),
            (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
        ],
        None,
    )
    .await;
    assert_eq!(r_loc.status, 200);
    assert!(r_loc.headers.get("content-security-policy").is_none());
    assert_eq!(
        r_loc
            .headers
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://LOCALHOST:{port}").as_str())
    );

    let r_10 = send_http(
        port,
        Method::GET,
        "/api/cors-10",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(r_10.status, 200);
    assert_eq!(
        r_10.headers
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://10.0.2.2:{port}").as_str())
    );

    let r_ext = send_http(
        port,
        Method::GET,
        "/api/cors-ext",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(r_ext.status, 200);
    assert_eq!(
        r_ext
            .headers
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("https://example.test")
    );

    let raw_101 = send_raw_http(
        port,
        format!(
            "GET /api/cors-101 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        raw_101.starts_with("HTTP/1.1 101 Switching Protocols"),
        "unexpected 101 response: {raw_101}"
    );
    assert!(
        !raw_101
            .to_ascii_lowercase()
            .contains("content-security-policy:")
    );
    assert!(
        raw_101.to_ascii_lowercase().contains(&format!(
            "access-control-allow-origin: http://localhost:{port}"
        )),
        "expected restored 101 ACAO in: {raw_101}"
    );
    assert!(
        raw_101.contains(&format!("http://LOCALHOST:{port}")),
        "expected case-preserved 101 ACAO in: {raw_101}"
    );

    let mut ws = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws");
    let ws_req = format!(
        "GET /ws?cors_reject=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    );
    ws.write_all(ws_req.as_bytes()).await.expect("write ws");
    ws.flush().await.expect("flush ws");
    let mut ws_buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), ws.read_to_end(&mut ws_buf)).await;
    let ws_text = String::from_utf8_lossy(&ws_buf);
    assert!(ws_text.starts_with("HTTP/1.1 403 Forbidden"));
    assert!(
        ws_text.to_ascii_lowercase().contains(&format!(
            "access-control-allow-origin: http://10.0.2.2:{port}"
        )),
        "expected restored WS ACAO in: {ws_text}"
    );

    let mut ws_101 = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect ws 101");
    let ws_101_req = format!(
        "GET /ws?cors_101=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
    );
    ws_101
        .write_all(ws_101_req.as_bytes())
        .await
        .expect("write ws 101");
    ws_101.flush().await.expect("flush ws 101");
    let mut ws_101_buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), ws_101.read_to_end(&mut ws_101_buf)).await;
    let ws_101_text = String::from_utf8_lossy(&ws_101_buf);
    assert!(
        ws_101_text.starts_with("HTTP/1.1 101 Switching Protocols"),
        "unexpected WS 101: {ws_101_text}"
    );
    assert!(
        ws_101_text.to_ascii_lowercase().contains(&format!(
            "access-control-allow-origin: http://localhost:{port}"
        )),
        "expected restored WS 101 ACAO in: {ws_101_text}"
    );
    assert!(
        ws_101_text.contains(&format!("http://LOCALHOST:{port}")),
        "expected case-preserved WS 101 ACAO in: {ws_101_text}"
    );

    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn strangler_shutdown_proxy_exits_on_200_only() {
    let calls = Arc::new(AtomicU64::new(0));
    let calls_srv = Arc::clone(&calls);

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind shutdown upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let seq_counter = Arc::clone(&calls_srv);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let seq = seq_counter.fetch_add(1, Ordering::SeqCst) + 1;
                        let (status, body) = if seq == 1 {
                            ("403 Forbidden", "{\"error\":{\"code\":\"forbidden\"}}")
                        } else {
                            ("200 OK", "{\"ok\":true}")
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.flush().await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut cfg = test_config(0, HostMode::BootHold);
    cfg.headless_host = true;
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None)
        .await
        .expect("spawn shutdown server");
    let port = server.port();

    let denied = send_http(
        port,
        Method::POST,
        "/api/shutdown",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(denied.status, 403);
    tokio::time::sleep(Duration::from_millis(120)).await;
    let health = send_http(port, Method::GET, "/api/health", &[], None).await;
    assert_eq!(health.status, 200);
    assert_eq!(server.current_host_mode(), HostMode::BootHold);

    let ok_res = send_http(
        port,
        Method::POST,
        "/api/shutdown",
        &[(AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}"))],
        None,
    )
    .await;
    assert_eq!(ok_res.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&ok_res.body).expect("parse 200 shutdown"),
        json!({ "ok": true })
    );
    assert_eq!(server.current_host_mode(), HostMode::BootHold);

    tokio::time::timeout(Duration::from_secs(2), server.wait())
        .await
        .expect("shutdown server exit timeout")
        .expect("shutdown server exit clean");

    let _ = up_tx.send(());
    let _ = upstream_task.await;

    let stalled_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stalled shutdown upstream");
    let stalled_port = stalled_listener.local_addr().expect("stalled addr").port();
    let (stalled_tx, mut stalled_rx) = oneshot::channel::<()>();
    let stalled_task = tokio::spawn(async move {
        let Ok((mut stream, _)) = stalled_listener.accept().await else {
            return;
        };
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            let Ok(n) = stream.read(&mut tmp).await else {
                return;
            };
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let head_and_chunk = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\na\r\ndata: ok\n\n\r\n";
        let _ = stream.write_all(head_and_chunk).await;
        let _ = stream.flush().await;
        let _ = (&mut stalled_rx).await;
    });

    let mut stalled_cfg = test_config(0, HostMode::BootHold);
    stalled_cfg.headless_host = true;
    stalled_cfg.legacy_upstream = Some(format!("http://127.0.0.1:{stalled_port}"));
    let stalled_server = spawn_server(stalled_cfg, None)
        .await
        .expect("spawn stalled shutdown server");
    let s_port = stalled_server.port();

    let mut client = TcpStream::connect(("127.0.0.1", s_port))
        .await
        .expect("connect stalled shutdown client");
    let req = format!(
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:{s_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\n\r\n"
    );
    client
        .write_all(req.as_bytes())
        .await
        .expect("write shutdown req");
    client.flush().await.expect("flush shutdown req");

    let mut resp_buf = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), client.read(&mut chunk))
            .await
            .expect("stalled shutdown chunk timeout")
            .expect("read stalled shutdown chunk");
        assert!(n > 0);
        resp_buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&resp_buf);
        if text.starts_with("HTTP/1.1 200 OK") && text.contains("data: ok\n\n") {
            break;
        }
    }
    assert_eq!(stalled_server.current_host_mode(), HostMode::BootHold);

    let wait_res = tokio::time::timeout(Duration::from_secs(4), stalled_server.wait())
        .await
        .expect("stalled streamed shutdown did not exit within 4s");
    assert!(
        matches!(wait_res, Ok(())),
        "unexpected stalled exit: {wait_res:?}"
    );

    drop(client);
    let _ = stalled_tx.send(());
    let _ = stalled_task.await;
}

#[tokio::test]
async fn proxy_response_header_timeout_supports_long_lived_requests() {
    assert!(af_desk_server::proxy::RESPONSE_HEADER_TIMEOUT >= Duration::from_secs(180));
}

#[tokio::test]
async fn proxy_preserves_chunked_request_framing() {
    struct CapturedChunkedReq {
        head: String,
        body: Vec<u8>,
    }

    let captured: Arc<tokio::sync::Mutex<Vec<CapturedChunkedReq>>> =
        Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let captured_srv = Arc::clone(&captured);

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind chunked upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let cap = Arc::clone(&captured_srv);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        let head_end = loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                        };
                        let head_text = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                        let head_lower = head_text.to_ascii_lowercase();
                        let mut rest = buf[head_end..].to_vec();
                        let mut decoded = Vec::new();
                        if head_lower.contains("transfer-encoding: chunked") {
                            let mut cursor = 0usize;
                            loop {
                                while !rest[cursor..].windows(2).any(|w| w == b"\r\n") {
                                    let Ok(n) = stream.read(&mut tmp).await else { return; };
                                    if n == 0 {
                                        return;
                                    }
                                    rest.extend_from_slice(&tmp[..n]);
                                }
                                let crlf_rel = rest[cursor..].windows(2).position(|w| w == b"\r\n").expect("crlf");
                                let size_hex = std::str::from_utf8(&rest[cursor..cursor + crlf_rel]).expect("chunk size utf8");
                                let chunk_len = usize::from_str_radix(size_hex.trim(), 16).expect("chunk hex");
                                cursor += crlf_rel + 2;
                                if chunk_len == 0 {
                                    while rest.len() < cursor + 2 {
                                        let Ok(n) = stream.read(&mut tmp).await else { return; };
                                        if n == 0 {
                                            break;
                                        }
                                        rest.extend_from_slice(&tmp[..n]);
                                    }
                                    break;
                                }
                                while rest.len() < cursor + chunk_len + 2 {
                                    let Ok(n) = stream.read(&mut tmp).await else { return; };
                                    if n == 0 {
                                        return;
                                    }
                                    rest.extend_from_slice(&tmp[..n]);
                                }
                                decoded.extend_from_slice(&rest[cursor..cursor + chunk_len]);
                                cursor += chunk_len + 2;
                            }
                        } else if let Some(cl_line) = head_lower
                            .lines()
                            .find(|l| l.starts_with("content-length:"))
                            && let Ok(cl) = cl_line
                                .trim_start_matches("content-length:")
                                .trim()
                                .parse::<usize>()
                        {
                            while rest.len() < cl {
                                let Ok(n) = stream.read(&mut tmp).await else { return; };
                                if n == 0 {
                                    return;
                                }
                                rest.extend_from_slice(&tmp[..n]);
                            }
                            decoded.extend_from_slice(&rest[..cl]);
                        }
                        cap.lock().await.push(CapturedChunkedReq {
                            head: head_text,
                            body: decoded,
                        });
                        let body = b"{\"ok\":true}";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.write_all(body).await;
                        let _ = stream.flush().await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None).await.expect("spawn chunked server");
    let port = server.port();

    let raw_nonempty = send_raw_http(
        port,
        format!(
            "POST /api/stt HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        raw_nonempty.starts_with("HTTP/1.1 200 OK"),
        "unexpected response: {raw_nonempty}"
    );
    assert!(raw_nonempty.contains("{\"ok\":true}"));

    let raw_empty = send_raw_http(
        port,
        format!(
            "POST /api/stt HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        raw_empty.starts_with("HTTP/1.1 200 OK"),
        "unexpected empty response: {raw_empty}"
    );

    let raw_get = send_raw_http(
        port,
        format!(
            "GET /api/chunked-get HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        raw_get.starts_with("HTTP/1.1 200 OK"),
        "unexpected get chunked response: {raw_get}"
    );

    let seen = captured.lock().await;
    assert_eq!(seen.len(), 3);
    for (idx, req) in seen.iter().enumerate() {
        let head = &req.head;
        let body = &req.body;
        let lower = head.to_ascii_lowercase();
        if idx < 2 {
            assert!(
                lower.contains("transfer-encoding: chunked"),
                "req {idx} missing transfer-encoding: chunked in:\n{head}"
            );
            assert!(
                !lower.contains("content-length:"),
                "req {idx} unexpectedly had content-length in:\n{head}"
            );
            if idx == 0 {
                assert_eq!(body, b"hello world");
            } else {
                assert!(body.is_empty());
            }
        } else {
            assert!(
                lower.contains("content-length: 11"),
                "GET req missing content-length: 11 in:\n{head}"
            );
            assert!(
                !lower.contains("transfer-encoding:"),
                "GET req unexpectedly had transfer-encoding in:\n{head}"
            );
            assert_eq!(body, b"hello world");
        }
    }
    drop(seen);

    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[test]
fn lock_does_not_leave_mutex_file_in_home_dir() {
    let dir = temp_path("clean-lock-dir", "dir");
    std::fs::create_dir_all(&dir).expect("create lock dir");
    let mut lock = DeskServerLock::acquire(&dir).expect("acquire lock");
    lock.release();
    let entries: Vec<_> = std::fs::read_dir(&dir).expect("read lock dir").collect();
    assert!(
        entries.is_empty(),
        "expected empty dir after release, got {entries:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn proxy_propagates_client_disconnect_during_header_wait_and_non_sse_stream() {
    let (hdr_seen_tx, hdr_seen_rx) = oneshot::channel::<()>();
    let (hdr_disc_tx, hdr_disc_rx) = oneshot::channel::<bool>();
    let (stream_disc_tx, stream_disc_rx) = oneshot::channel::<bool>();

    let hdr_seen_cell = Arc::new(tokio::sync::Mutex::new(Some(hdr_seen_tx)));
    let hdr_disc_cell = Arc::new(tokio::sync::Mutex::new(Some(hdr_disc_tx)));
    let stream_disc_cell = Arc::new(tokio::sync::Mutex::new(Some(stream_disc_tx)));

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind disconnect upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let hdr_seen_cell = Arc::clone(&hdr_seen_cell);
                    let hdr_disc_cell = Arc::clone(&hdr_disc_cell);
                    let stream_disc_cell = Arc::clone(&stream_disc_cell);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        let head_end = loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                        };
                        let head_text = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                        let path = head_text
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("");
                        if path == "/api/stt" {
                            while buf.len() < head_end + 2 {
                                let Ok(n) = stream.read(&mut tmp).await else { return; };
                                if n == 0 {
                                    return;
                                }
                                buf.extend_from_slice(&tmp[..n]);
                            }
                            if let Some(tx) = hdr_seen_cell.lock().await.take() {
                                let _ = tx.send(());
                            }
                            let mut probe = [0u8; 64];
                            let disconnected = tokio::time::timeout(
                                Duration::from_secs(1),
                                stream.read(&mut probe),
                            )
                            .await
                            .is_ok_and(|res| !matches!(res, Ok(n) if n > 0));
                            if let Some(tx) = hdr_disc_cell.lock().await.take() {
                                let _ = tx.send(disconnected);
                            }
                        } else {
                            let head_and_chunk = b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n";
                            if stream.write_all(head_and_chunk).await.is_err()
                                || stream.flush().await.is_err()
                            {
                                return;
                            }
                            let mut probe = [0u8; 64];
                            let disconnected = tokio::time::timeout(
                                Duration::from_secs(1),
                                stream.read(&mut probe),
                            )
                            .await
                            .is_ok_and(|res| !matches!(res, Ok(n) if n > 0));
                            if let Some(tx) = stream_disc_cell.lock().await.take() {
                                let _ = tx.send(disconnected);
                            }
                        }
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut cfg = test_config(0, HostMode::Normal);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let server = spawn_server(cfg, None)
        .await
        .expect("spawn disconnect server");
    let port = server.port();

    let mut slow_client = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect slow header client");
    let req1 = format!(
        "POST /api/stt HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: 2\r\n\r\nhi"
    );
    slow_client
        .write_all(req1.as_bytes())
        .await
        .expect("write slow header req");
    slow_client.flush().await.expect("flush slow header req");
    tokio::time::timeout(Duration::from_secs(2), hdr_seen_rx)
        .await
        .expect("upstream did not observe slow header req")
        .expect("hdr_seen_rx closed");
    drop(slow_client);
    let hdr_disconnected = tokio::time::timeout(Duration::from_secs(1), hdr_disc_rx)
        .await
        .expect("header disconnect wait timed out")
        .expect("hdr_disc_rx closed");
    assert!(
        hdr_disconnected,
        "expected upstream to observe client disconnect during header wait"
    );

    let mut audio_client = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect audio stream client");
    let req2 = format!(
        "GET /api/voice/speak HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\n\r\n"
    );
    audio_client
        .write_all(req2.as_bytes())
        .await
        .expect("write audio req");
    audio_client.flush().await.expect("flush audio req");

    let mut out = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), audio_client.read(&mut chunk))
            .await
            .expect("audio chunk read timeout")
            .expect("audio chunk read error");
        assert!(n > 0);
        out.extend_from_slice(&chunk[..n]);
        if out.windows(5).any(|w| w == b"hello") {
            break;
        }
    }
    drop(audio_client);
    let stream_disconnected = tokio::time::timeout(Duration::from_secs(1), stream_disc_rx)
        .await
        .expect("non-SSE stream disconnect wait timed out")
        .expect("stream_disc_rx closed");
    assert!(
        stream_disconnected,
        "expected upstream to observe client disconnect during non-SSE stream"
    );

    server.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn strangler_resume_and_shutdown_complete_even_if_client_disconnects() {
    let (resume_done_tx, resume_done_rx) = oneshot::channel::<()>();
    let (shut_done_tx, shut_done_rx) = oneshot::channel::<()>();
    let resume_done_cell = Arc::new(tokio::sync::Mutex::new(Some(resume_done_tx)));
    let shut_done_cell = Arc::new(tokio::sync::Mutex::new(Some(shut_done_tx)));

    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind disconnect resume upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let resume_done_cell = Arc::clone(&resume_done_cell);
                    let shut_done_cell = Arc::clone(&shut_done_cell);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let head_text = String::from_utf8_lossy(&buf);
                        let path = head_text
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("");
                        tokio::time::sleep(Duration::from_millis(80)).await;
                        let body = b"{\"ok\":true}";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.write_all(body).await;
                        let _ = stream.flush().await;
                        if path == "/api/host/resume" {
                            if let Some(tx) = resume_done_cell.lock().await.take() {
                                let _ = tx.send(());
                            }
                        } else if path == "/api/shutdown"
                            && let Some(tx) = shut_done_cell.lock().await.take()
                        {
                            let _ = tx.send(());
                        }
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut resume_cfg = test_config(0, HostMode::BootHold);
    resume_cfg.headless_host = true;
    resume_cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let resume_server = spawn_server(resume_cfg, None)
        .await
        .expect("spawn disconnect resume server");
    let resume_port = resume_server.port();

    let mut resume_client = TcpStream::connect(("127.0.0.1", resume_port))
        .await
        .expect("connect resume client");
    let resume_req = format!(
        "POST /api/host/resume HTTP/1.1\r\nHost: 127.0.0.1:{resume_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    resume_client
        .write_all(resume_req.as_bytes())
        .await
        .expect("write resume req");
    resume_client.flush().await.expect("flush resume req");
    drop(resume_client);

    tokio::time::timeout(Duration::from_secs(2), resume_done_rx)
        .await
        .expect("resume upstream did not finish")
        .expect("resume_done_rx closed");
    let mode_deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while resume_server.current_host_mode() != HostMode::Normal
        && tokio::time::Instant::now() < mode_deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(resume_server.current_host_mode(), HostMode::Normal);
    let resume_wait = tokio::time::timeout(Duration::from_secs(2), resume_server.wait())
        .await
        .expect("resume server did not exit after client disconnect");
    assert!(
        matches!(resume_wait, Ok(())),
        "unexpected resume exit: {resume_wait:?}"
    );

    let mut shut_cfg = test_config(0, HostMode::BootHold);
    shut_cfg.headless_host = true;
    shut_cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let shut_server = spawn_server(shut_cfg, None)
        .await
        .expect("spawn disconnect shutdown server");
    let shut_port = shut_server.port();

    let mut shut_client = TcpStream::connect(("127.0.0.1", shut_port))
        .await
        .expect("connect shutdown client");
    let shut_req = format!(
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:{shut_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
    );
    shut_client
        .write_all(shut_req.as_bytes())
        .await
        .expect("write shutdown req");
    shut_client.flush().await.expect("flush shutdown req");
    drop(shut_client);

    tokio::time::timeout(Duration::from_secs(2), shut_done_rx)
        .await
        .expect("shutdown upstream did not finish")
        .expect("shut_done_rx closed");
    assert_eq!(shut_server.current_host_mode(), HostMode::BootHold);
    let shut_wait = tokio::time::timeout(Duration::from_secs(2), shut_server.wait())
        .await
        .expect("shutdown server did not exit after client disconnect");
    assert!(
        matches!(shut_wait, Ok(())),
        "unexpected shutdown exit: {shut_wait:?}"
    );

    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[cfg(unix)]
#[test]
fn desk_server_lock_rejects_symlink_with_trailing_slash_and_non_directory() {
    let base = temp_path("lock-symlink-slash", "dir");
    std::fs::create_dir_all(&base).expect("create temp base");
    let real_dir = base.join("real-home");
    std::fs::create_dir_all(&real_dir).expect("create real lock dir");
    let sym_dir = base.join("sym-home");
    std::os::unix::fs::symlink(&real_dir, &sym_dir).expect("create dir symlink");
    let regular_file = base.join("not-a-dir");
    std::fs::write(&regular_file, "file").expect("create regular file");

    assert!(matches!(
        DeskServerLock::acquire(&sym_dir),
        Err(LockError::SymlinkRejected(_))
    ));
    let sym_with_slash = PathBuf::from(format!("{}/", sym_dir.display()));
    assert!(matches!(
        DeskServerLock::acquire(&sym_with_slash),
        Err(LockError::SymlinkRejected(_))
    ));
    let sym_with_dot = PathBuf::from(format!("{}/.", sym_dir.display()));
    assert!(matches!(
        DeskServerLock::acquire(&sym_with_dot),
        Err(LockError::SymlinkRejected(_))
    ));
    let sym_with_dot_slash = PathBuf::from(format!("{}/./", sym_dir.display()));
    assert!(matches!(
        DeskServerLock::acquire(&sym_with_dot_slash),
        Err(LockError::SymlinkRejected(_))
    ));
    assert!(matches!(
        DeskServerLock::acquire(&regular_file),
        Err(LockError::NotDirectory(_))
    ));

    let real_parent = base.join("real-parent");
    let real_sub = real_parent.join("sub");
    let real_sib = real_parent.join("sib");
    std::fs::create_dir_all(&real_sub).expect("create real_sub");
    std::fs::create_dir_all(&real_sib).expect("create real_sib");
    let sym_sub = base.join("sym-sub");
    std::os::unix::fs::symlink(&real_sub, &sym_sub).expect("create sub symlink");
    assert!(paths_refer_to_same_dir(
        &sym_sub.join("missing-child"),
        &real_sub.join("missing-child")
    ));
    assert!(paths_refer_to_same_dir(
        &sym_sub.join("../sib/missing-leaf"),
        &real_sib.join("missing-leaf")
    ));
    let real_top_home = base.join("home");
    std::fs::create_dir_all(&real_top_home).expect("create real_top_home");
    let sym_top_sub = base.join("sym-top-sub");
    std::os::unix::fs::symlink(&real_sub, &sym_top_sub).expect("create top sub symlink");
    assert!(paths_refer_to_same_dir(
        &sym_top_sub.join("../home"),
        &real_top_home
    ));
    assert!(paths_refer_to_same_dir(
        &sym_top_sub.join("../home"),
        &real_sub.join("../home")
    ));

    let abs_dangling_target = base.join("missing-abs-ts-home");
    let abs_dangling_link = base.join("sym-dangling-abs");
    std::os::unix::fs::symlink(&abs_dangling_target, &abs_dangling_link)
        .expect("create abs dangling symlink");
    assert!(paths_refer_to_same_dir(
        &abs_dangling_link,
        &abs_dangling_target
    ));
    assert!(paths_refer_to_same_dir(
        &abs_dangling_link.join("sub"),
        &abs_dangling_target.join("sub")
    ));
    let empty_home_res = UserHomeResolution {
        dirs: Vec::new(),
        account_home_resolved: false,
    };
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(abs_dangling_link.clone()),
            None,
            abs_dangling_target.to_str(),
            None,
            &[],
            &empty_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));

    let rel_dangling_target = base.join("missing-rel-ts-home");
    let rel_dangling_link = base.join("sym-dangling-rel");
    std::os::unix::fs::symlink(Path::new("missing-rel-ts-home"), &rel_dangling_link)
        .expect("create rel dangling symlink");
    assert!(paths_refer_to_same_dir(
        &rel_dangling_link,
        &rel_dangling_target
    ));
    assert!(paths_refer_to_same_dir(
        &rel_dangling_link.join("sub"),
        &rel_dangling_target.join("sub")
    ));
    assert!(matches!(
        resolve_lock_home_with_home_resolution(
            Some(rel_dangling_link.join("sub")),
            None,
            None,
            None,
            &[rel_dangling_target.join("sub")],
            &empty_home_res,
            true
        ),
        Err(ConfigError::StranglerLockHomeSharesTsHome)
    ));

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn config_home_resolution_case_fold_and_os_home_parsers() {
    use std::ffi::OsString;

    assert!(suffixes_equal_with_case_fold(
        &[OsString::from(".AgentFlow-Desk")],
        &[OsString::from(".agentflow-desk")],
        true
    ));
    assert!(!suffixes_equal_with_case_fold(
        &[OsString::from(".AgentFlow-Desk")],
        &[OsString::from(".agentflow-desk")],
        false
    ));
    assert!(!suffixes_equal_with_case_fold(
        &[OsString::from("a"), OsString::from("b")],
        &[OsString::from("a")],
        true
    ));

    #[cfg(any(target_os = "macos", windows))]
    {
        let base = temp_path("case-fold-home", "dir");
        std::fs::create_dir_all(&base).expect("create case fold base");
        assert!(paths_refer_to_same_dir(
            &base.join(".AgentFlow-Desk"),
            &base.join(".agentflow-desk")
        ));
        let _ = std::fs::remove_dir_all(&base);
    }

    let passwd_sample = "# comment\n+\n+::::::\nshort:x:1\nalice:x:501:20:Alice:/Users/wrong\nalice:x:501:20:Alice:/Users/extra:/bin/zsh:ignored\nroot:x:0:0:root:/var/root:/bin/sh\nalice:x:501:20:Alice:/Users/alice:/bin/zsh\nempty:x:502:20:::/bin/false\n";
    assert_eq!(
        parse_passwd_home_for_uid(passwd_sample, 501),
        Some(PathBuf::from("/Users/alice"))
    );
    assert_eq!(parse_passwd_home_for_uid(passwd_sample, 502), None);
    assert_eq!(parse_passwd_home_for_uid(passwd_sample, 999), None);

    assert_eq!(
        parse_dscl_nfs_home("NFSHomeDirectory: /Users/alice\n"),
        Some(PathBuf::from("/Users/alice"))
    );
    assert_eq!(
        parse_dscl_nfs_home("NFSHomeDirectory:\n /Users/Alice Smith\n"),
        Some(PathBuf::from("/Users/Alice Smith"))
    );
    assert_eq!(parse_dscl_nfs_home("OtherKey: /tmp\n"), None);

    #[cfg(unix)]
    {
        let os_home =
            resolve_os_home_without_env().expect("Unix OS home must resolve without HOME");
        assert!(os_home.is_absolute());
    }
    #[cfg(not(unix))]
    {
        assert!(resolve_os_home_without_env().is_none());
    }
}

#[tokio::test]
async fn desk_server_lock_dedicated_refuses_legacy_ts_home_markers() {
    for marker in [
        "server.json",
        "agentflow.db",
        "codeden.db",
        "install-token",
        "remote-access.json",
    ] {
        let dir = temp_path("legacy-marker", "dir");
        std::fs::create_dir_all(&dir).expect("create marker dir");
        std::fs::write(dir.join(marker), "{}").expect("write TS home marker");

        assert!(
            matches!(
                DeskServerLock::acquire_dedicated(&dir),
                Err(LockError::SharesLegacyTsHome(_))
            ),
            "expected SharesLegacyTsHome for marker {marker}"
        );

        let mut standalone = DeskServerLock::acquire(&dir)
            .expect("standalone acquire must permit existing TS home markers");
        standalone.release();

        let mut strangler_cfg = test_config(0, HostMode::Normal);
        strangler_cfg.legacy_upstream = Some("http://127.0.0.1:1".to_string());
        strangler_cfg.lock_home = dir.clone();
        let err = match ServerState::from_config(strangler_cfg, 0, None).await {
            Ok(_) => panic!("ServerState::from_config must fail on TS data marker {marker}"),
            Err(err) => err,
        };
        assert!(
            err.to_string()
                .contains("refusing to share lock home with legacy TS data directory"),
            "unexpected error for marker {marker}: {err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn port_80_bare_origin_allowlist_and_acao_fidelity() {
    use af_desk_server::auth::AuthConfig;
    use af_desk_server::proxy::rewrite_acao_for_client;

    let auth_80 = AuthConfig::new(TEST_TOKEN.to_string(), 80, &[]);
    assert!(auth_80.allowed_origins.contains("http://127.0.0.1"));
    assert!(auth_80.allowed_origins.contains("http://localhost"));
    assert!(auth_80.allowed_origins.contains("http://[::1]"));
    assert!(
        auth_80
            .allowed_origins
            .contains(&format!("http://{}", auth_80.ui_host))
    );
    assert!(auth_80.allowed_origins.contains("http://127.0.0.1:80"));
    assert!(auth_80.allowed_origins.contains("http://localhost:80"));
    assert!(auth_80.allowed_origins.contains("http://[::1]:80"));
    assert!(
        auth_80
            .allowed_origins
            .contains(&format!("http://{}:80", auth_80.ui_host))
    );
    assert!(!auth_80.allowed_origins.contains("http://evil.test"));

    let auth_non80 = AuthConfig::new(TEST_TOKEN.to_string(), 4317, &[]);
    assert!(!auth_non80.allowed_origins.contains("http://127.0.0.1"));
    assert!(auth_non80.allowed_origins.contains("http://127.0.0.1:4317"));

    assert_eq!(
        rewrite_acao_for_client("http://127.0.0.1:4317", 4317, 80, true),
        "http://127.0.0.1"
    );
    assert_eq!(
        rewrite_acao_for_client("http://127.0.0.1:4317", 4317, 80, false),
        "http://127.0.0.1:80"
    );
    assert_eq!(
        rewrite_acao_for_client("http://localhost:4317", 4317, 80, true),
        "http://localhost"
    );
    assert_eq!(
        rewrite_acao_for_client("http://LOCALHOST:80", 4317, 80, true),
        "http://LOCALHOST"
    );
    assert_eq!(
        rewrite_acao_for_client("http://[::1]:4317", 4317, 80, true),
        "http://[::1]"
    );
    assert_eq!(
        rewrite_acao_for_client("https://example.test", 4317, 80, true),
        "https://example.test"
    );
}

#[tokio::test]
async fn ws_101_port_80_acao_and_rejected_ws_upgrade_empty_body() {
    let upstream_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind ws 101 port 80 upstream");
    let upstream_port = upstream_listener
        .local_addr()
        .expect("upstream addr")
        .port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();

    let upstream_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = stream.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let resp = format!(
                            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nAccess-Control-Allow-Origin: http://localhost:{upstream_port}\r\n\r\n"
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.flush().await;
                    });
                }
            }
        }
    });

    let target = UpstreamTarget::parse(&format!("http://127.0.0.1:{upstream_port}"))
        .expect("parse ws upstream");

    for (send_bare_origin, expected_acao) in [
        (true, "access-control-allow-origin: http://localhost\r\n"),
        (
            false,
            "access-control-allow-origin: http://localhost:80\r\n",
        ),
    ] {
        let (mut client_side, server_side) = tokio::io::duplex(4096);
        let target_clone = target.clone();
        let fwd_task = tokio::spawn(async move {
            let service =
                hyper::service::service_fn(move |mut req: Request<hyper::body::Incoming>| {
                    let target = target_clone.clone();
                    async move {
                        let on_upgrade = hyper::upgrade::on(&mut req);
                        let (parts, _) = req.into_parts();
                        let (resp, _tunnel) = forward_websocket_upgrade(
                            &target,
                            &parts,
                            Bytes::new(),
                            Some(on_upgrade),
                            WsUpgradeOpts {
                                rust_port: 80,
                                csp_host: Some("localhost"),
                                strip_token: false,
                                rust_set_cookie: None,
                                pre_response_1xx: None,
                            },
                        )
                        .await;
                        Ok::<_, std::convert::Infallible>(resp)
                    }
                });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(server_side), service)
                .with_upgrades()
                .await;
        });
        let raw_ws_req = if send_bare_origin {
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nOrigin: http://localhost\r\n\r\n"
        } else {
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
        };
        client_side
            .write_all(raw_ws_req.as_bytes())
            .await
            .expect("write ws 101 req");
        client_side.flush().await.expect("flush ws 101 req");
        let mut out = Vec::new();
        let mut chunk = [0u8; 512];
        loop {
            let n = tokio::time::timeout(Duration::from_secs(2), client_side.read(&mut chunk))
                .await
                .expect("ws 101 read timeout")
                .expect("ws 101 read err");
            assert!(n > 0);
            out.extend_from_slice(&chunk[..n]);
            if out.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        drop(client_side);
        let _ = tokio::time::timeout(Duration::from_secs(2), fwd_task).await;
        let out_text = String::from_utf8_lossy(&out);
        assert!(
            out_text.starts_with("HTTP/1.1 101 Switching Protocols"),
            "unexpected 101: {out_text}"
        );
        assert!(
            out_text.to_ascii_lowercase().contains(expected_acao),
            "expected `{expected_acao}` in:\n{out_text}"
        );
    }

    let _ = up_tx.send(());
    let _ = upstream_task.await;

    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn ws reject server");
    let port = server.port();
    for (auth_header, expected_status) in [
        ("", "HTTP/1.1 401"),
        (
            &format!("Authorization: Bearer {TEST_TOKEN}\r\n") as &str,
            "HTTP/1.1 404",
        ),
    ] {
        for method_name in ["GET", "HEAD"] {
            let raw_ws_reject = send_raw_http(
                port,
                format!(
                    "{method_name} /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_header}Connection: Upgrade\r\nUpgrade: websocket\r\n\r\n"
                )
                .as_bytes(),
            )
            .await;
            let (head_part, body_part) = raw_ws_reject
                .split_once("\r\n\r\n")
                .expect("CRLF terminator in rejected WS response");
            assert!(
                head_part.starts_with(expected_status),
                "unexpected status for {method_name} ({expected_status}): {head_part}"
            );
            let head_lower = head_part.to_ascii_lowercase();
            assert!(
                head_lower.contains("content-length: 0\r\n")
                    || head_lower.ends_with("content-length: 0"),
                "expected content-length: 0 for {method_name} ({expected_status}), got: {head_part}"
            );
            assert!(head_lower.contains("connection: close"));
            assert!(head_lower.contains("content-type: application/json"));
            assert!(
                body_part.is_empty(),
                "expected empty body on rejected {method_name} WS upgrade ({expected_status}), got: {body_part:?}"
            );
        }
    }

    server.shutdown().await;
}

#[tokio::test]
async fn round47_hono_host_abs_url_chunked_get_and_boot_hold_parity() {
    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn normal server");
    let port = server.port();

    for fast_host in [
        "127.1:4317",
        "0x7f.1:4317",
        "0177.0.0.1:4317",
        "2130706433",
        "127.0.0.1.",
        "0X7F.1:4317",
    ] {
        let raw = send_raw_http_single(
            port,
            format!("GET /api/health HTTP/1.1\r\nHost: {fast_host}\r\n\r\n").as_bytes(),
        )
        .await;
        let (head, body) = raw.split_once("\r\n\r\n").expect("head+body");
        assert!(
            head.starts_with("HTTP/1.1 403"),
            "expected 403 for {fast_host}, got: {head}"
        );
        assert_eq!(body, "Forbidden host", "wrong body for {fast_host}");
    }

    let non_ws_upgrade_bad_port = send_raw_http_single(
        port,
        b"GET /api/health HTTP/1.1\r\nHost: localhost:not-a-port\r\nUpgrade: websocket\r\n\r\n",
    )
    .await;
    let (nu_head, nu_body) = non_ws_upgrade_bad_port
        .split_once("\r\n\r\n")
        .expect("head+body");
    assert!(
        nu_head.starts_with("HTTP/1.1 400"),
        "expected 400 for invalid host port, got: {nu_head}"
    );
    assert!(nu_body.is_empty(), "expected empty body: {nu_body:?}");

    server.shutdown().await;

    let bh_server = spawn_server(test_config(0, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    let bh_port = bh_server.port();

    let mut stream = TcpStream::connect(("127.0.0.1", bh_port))
        .await
        .expect("connect boot-hold server");
    let req = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{bh_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: 100\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write head");
    stream.flush().await.expect("flush head");

    let mut raw_buf = Vec::new();
    let mut tmp = [0u8; 2048];
    let read_res = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let n = stream.read(&mut tmp).await.expect("read boot-hold resp");
            if n == 0 {
                break;
            }
            raw_buf.extend_from_slice(&tmp[..n]);
            let text = String::from_utf8_lossy(&raw_buf);
            if let Some((_, body)) = text.split_once("\r\n\r\n")
                && body.contains("host_boot_hold")
            {
                break;
            }
        }
    })
    .await;
    assert!(
        read_res.is_ok(),
        "expected immediate 409 host_boot_hold without waiting for body"
    );
    let resp_text = String::from_utf8_lossy(&raw_buf);
    let (bh_head, bh_body) = resp_text.split_once("\r\n\r\n").expect("bh head+body");
    assert!(
        bh_head.starts_with("HTTP/1.1 409"),
        "expected 409, got: {bh_head}"
    );
    let bh_json: Value = serde_json::from_str(bh_body).expect("parse boot-hold 409 json");
    assert_eq!(bh_json["error"]["code"], "host_boot_hold");

    drop(stream);
    bh_server.shutdown().await;
}

#[tokio::test]
async fn round48_shadow_dot_boot_hold_chunked_get_and_hono_target_parity() {
    let mixed_grant_uri: http::Uri = "/api/remote-image/grant-1/remote-image%5Cfoo/../grant-2"
        .parse()
        .expect("parse mixed grant uri");
    let mixed_redacted = redact_uri_path(&mixed_grant_uri);
    assert!(
        !mixed_redacted.contains("grant-1") && !mixed_redacted.contains("grant-2"),
        "expected both grant-1 and grant-2 redacted, got: {mixed_redacted}"
    );

    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn normal server");
    let port = server.port();

    let mut chunk_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect chunked get");
    let chunk_head_req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n"
    );
    chunk_stream
        .write_all(chunk_head_req.as_bytes())
        .await
        .expect("write partial chunked get");
    chunk_stream.flush().await.expect("flush partial chunked");
    let mut cg_buf = Vec::new();
    let mut cg_tmp = [0u8; 2048];
    let cg_wait = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let n = chunk_stream
                .read(&mut cg_tmp)
                .await
                .expect("read chunked get");
            if n == 0 {
                break;
            }
            cg_buf.extend_from_slice(&cg_tmp[..n]);
            let text = String::from_utf8_lossy(&cg_buf);
            if let Some((_, b)) = text.split_once("\r\n\r\n")
                && b.contains("\"ok\":true")
            {
                break;
            }
        }
    })
    .await;
    assert!(
        cg_wait.is_ok(),
        "expected immediate 200 on incomplete chunked GET"
    );
    let cg_text = String::from_utf8_lossy(&cg_buf);
    assert!(
        cg_text.starts_with("HTTP/1.1 200"),
        "expected 200, got: {cg_text}"
    );
    drop(chunk_stream);

    server.shutdown().await;

    let bh_server = spawn_server(test_config(0, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    let bh_port = bh_server.port();

    let oversized_chunk = "a".repeat(1_200_000);
    let oversized_hex = format!("{:x}", oversized_chunk.len());
    let bh_chunked_raw = format!(
        "POST /api/af/start HTTP/1.1\r\nHost: 127.0.0.1:{bh_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n{oversized_hex}\r\n{oversized_chunk}\r\n0\r\n\r\n"
    );
    let bh_413 = send_raw_http_single(bh_port, bh_chunked_raw.as_bytes()).await;
    let (bh_413_head, _) = bh_413.split_once("\r\n\r\n").expect("413 head");
    assert!(
        bh_413_head.starts_with("HTTP/1.1 413"),
        "expected 413 on oversized chunked POST /api/af/start in boot-hold, got: {bh_413_head}"
    );

    let bh_sessions_cl_raw = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{bh_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Length: 67108865\r\n\r\n"
    );
    let bh_sessions_413 = send_raw_http_single(bh_port, bh_sessions_cl_raw.as_bytes()).await;
    let (bhs_413_head, _) = bh_sessions_413
        .split_once("\r\n\r\n")
        .expect("sessions 413 head");
    assert!(
        bhs_413_head.starts_with("HTTP/1.1 413"),
        "expected 413 on >64 MiB POST /api/sessions in boot-hold, got: {bhs_413_head}"
    );

    let bh_sessions_chunk_raw = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{bh_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n4000001\r\n"
    );
    let bh_sessions_chunk_413 =
        send_raw_http_single(bh_port, bh_sessions_chunk_raw.as_bytes()).await;
    let (bhsc_413_head, _) = bh_sessions_chunk_413
        .split_once("\r\n\r\n")
        .expect("sessions chunk 413 head");
    assert!(
        bhsc_413_head.starts_with("HTTP/1.1 413"),
        "expected 413 on >64 MiB chunked POST /api/sessions in boot-hold, got: {bhsc_413_head}"
    );

    let pct_api_413_raw = format!(
        "POST /%61pi/af/start HTTP/1.1\r\nHost: 127.0.0.1:{bh_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n{oversized_hex}\r\n{oversized_chunk}\r\n0\r\n\r\n"
    );
    let pct_api_413 = send_raw_http_single(bh_port, pct_api_413_raw.as_bytes()).await;
    let (pa_head, _) = pct_api_413
        .split_once("\r\n\r\n")
        .expect("pct api 413 head");
    assert!(
        pa_head.starts_with("HTTP/1.1 413"),
        "expected 413 on >1 MiB chunked POST /%61pi/af/start, got: {pa_head}"
    );

    bh_server.shutdown().await;
}

#[tokio::test]
async fn round49_shadow_pass_b_options_star_and_pipelined_chunked_get() {
    for raw_path in [
        "/api/remote-image/./g1/remote-image%5Cfoo/../grant-2",
        "/api/remote-image/./g1/remote-image%255Cfoo/../grant-2",
    ] {
        let uri: http::Uri = raw_path.parse().expect("parse dot slash grant uri");
        let redacted = redact_uri_path(&uri);
        assert!(
            !redacted.contains("g1") && !redacted.contains("grant-2"),
            "leaked grant in {raw_path} -> {redacted}"
        );
    }
    let grant_real: http::Uri = "/api/remote-image/foo%5Cbar/../grant-real"
        .parse()
        .expect("parse grant-real");
    let grant_real_redacted = redact_uri_path(&grant_real);
    assert!(
        !grant_real_redacted.contains("grant-real")
            && grant_real_redacted.contains("[REDACTED sha256:"),
        "expected grant-real redacted, got: {grant_real_redacted}"
    );

    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn normal server");
    let port = server.port();

    let abs_ok = send_raw_http_single(
        port,
        b"GET http://localhost/api/health HTTP/1.1\r\nHost: localhost\r\n\r\n",
    )
    .await;
    assert!(
        abs_ok.starts_with("HTTP/1.1 200"),
        "expected 200 on GET http://localhost/api/health, got: {abs_ok}"
    );

    let pipelined = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\nGET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let pipe_resp = send_raw_http(port, pipelined.as_bytes()).await;
    assert_eq!(
        pipe_resp.matches("HTTP/1.1 200 OK").count(),
        2,
        "expected two 200 OK responses on pipelined chunked GET, got:\n{pipe_resp}"
    );

    server.shutdown().await;
}

#[tokio::test]
async fn round50_shadow_subseg_options_star_abs_url_expect_and_many_trailers() {
    for raw_path in [
        "/api/remote-image/./grant-a/remote-image%5Cgrant-b",
        "/api/remote-image/g1/remote-image%5Csecret",
    ] {
        let uri: http::Uri = raw_path.parse().expect("parse subseg grant uri");
        let redacted = redact_uri_path(&uri);
        assert!(
            !redacted.contains("grant-a")
                && !redacted.contains("grant-b")
                && !redacted.contains("g1")
                && !redacted.contains("secret"),
            "leaked grant in {raw_path} -> {redacted}"
        );
    }
    let grant_real: http::Uri = "/api/remote-image/foo%5Cbar/../grant-real"
        .parse()
        .expect("parse grant-real");
    let grant_real_redacted = redact_uri_path(&grant_real);
    assert!(
        !grant_real_redacted.contains("grant-real")
            && grant_real_redacted.contains("[REDACTED sha256:"),
        "expected grant-real redacted, got: {grant_real_redacted}"
    );

    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn round50 normal server");
    let port = server.port();

    let mut trailers = String::new();
    for idx in 0..65 {
        trailers.push_str(&format!("X-T{idx}: {idx}\r\n"));
    }
    let pipelined_65 = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n{trailers}\r\nGET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let pipe65_resp = send_raw_http(port, pipelined_65.as_bytes()).await;
    assert_eq!(
        pipe65_resp.matches("HTTP/1.1 200 OK").count(),
        2,
        "expected two 200 OK responses on 65-trailer pipelined chunked GET, got:\n{pipe65_resp}"
    );

    server.shutdown().await;
}

#[tokio::test]
async fn round51_shadow_union_node_expect_connect_ws_star_punycode_and_split_trailers() {
    for (raw_path, forbidden) in [
        ("/api/remote-image%2Fgrant-a/other/grant-a", "grant-a"),
        ("/api/remote-image%2Fgrant-a/other/grant-a%5Cx", "grant-a"),
        (
            "/api/remote-image%2Fgrant-a/%252Fremote-image%252Fgrant-b",
            "grant-b",
        ),
        (
            "/api/remote-image/./grant-a/remote-image%5Cgrant-b",
            "grant-b",
        ),
    ] {
        let uri: http::Uri = raw_path.parse().expect("parse round51 grant uri");
        let redacted = redact_uri_path(&uri);
        assert!(
            !redacted.contains("grant-a") && !redacted.contains(forbidden),
            "leaked grant in {raw_path} -> {redacted}"
        );
    }

    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn round51 server");
    let port = server.port();

    for req in [
        b"GET /api/health HTTP/1.1\r\nExpect: 100-continue\r\n\r\n".as_slice(),
        b"GET /api/health HTTP/1.1\r\nExpect: foo\r\n\r\n".as_slice(),
        b"GET http://localhost/api/health HTTP/1.1\r\n\r\n".as_slice(),
    ] {
        let raw = send_raw_http(port, req).await;
        assert!(
            raw.starts_with("HTTP/1.1 400") && !raw.contains("100 Continue"),
            "expected immediate 400 without 100 Continue for {}, got: {raw}",
            String::from_utf8_lossy(req)
        );
    }

    let bad_trailer_req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nX-Bad: a\x01b\r\n\r\nGET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let bad_tr_resp = send_raw_http(port, bad_trailer_req.as_bytes()).await;
    assert_eq!(
        bad_tr_resp.matches("HTTP/1.1 200 OK").count(),
        1,
        "expected malformed trailer to close keep-alive after 1st response, got:\n{bad_tr_resp}"
    );

    server.shutdown().await;
}

#[tokio::test]
async fn round52_shadow_grants_userinfo_expect_ws_star_uts46_h2c_keepalive_chunk_and_limits() {
    for raw_path in [
        "/api/remote-image/grant-a/other/grant%09-a",
        "/api/remote-image/grant%09-a/other/grant-a",
        "/api/remote-image%2Fgrant-a/other/grant%0A-a",
        "/api/remote-image%2Fgrant-a/other/grant%0D-a",
        "/api/remote-image/grant-a/other/grant-a%3Ffoo",
        "/api/remote-image/grant-a/other/grant-a%23bar",
        "/api/remote-image%2Fgrant-a/other/grant%2509-a%3Fnext%3D1",
    ] {
        let uri: http::Uri = raw_path.parse().expect("parse round52 grant uri");
        let redacted = redact_uri_path(&uri);
        assert!(
            !redacted.contains("grant-a") && redacted.contains("[REDACTED sha256:"),
            "leaked grant in {raw_path} -> {redacted}"
        );
    }

    let mut hdrs = HeaderMap::new();
    hdrs.insert(
        REFERER,
        HeaderValue::from_static("https://alice:s3cr3t@example.com"),
    );
    hdrs.insert(
        LOCATION,
        HeaderValue::from_static("//bob:p4ssw0rd@example.com"),
    );
    let redacted_hdrs = redact_headers(&hdrs);
    assert_eq!(
        redacted_hdrs.get("referer").map(String::as_str),
        Some("https://[REDACTED]@example.com")
    );
    assert_eq!(
        redacted_hdrs.get("location").map(String::as_str),
        Some("//[REDACTED]@example.com")
    );

    for (raw_url, forbidden_tokens) in [
        (
            "https://alice:s3cr3t@example.com/api/remote-image/grant-u1",
            vec!["alice", "s3cr3t", "grant-u1"],
        ),
        (
            "//bob:p4ssw0rd@example.com/api/remote-image/grant-u2",
            vec!["bob", "p4ssw0rd", "grant-u2"],
        ),
        (
            "https://carol:pw%40123@example.com",
            vec!["carol", "pw%40123"],
        ),
        ("https://carol%3Apw%40example.com/a", vec!["carol", "pw"]),
        (
            "https://example.com/?next=https://dave:pw99@other.example",
            vec!["dave", "pw99"],
        ),
    ] {
        let mut h = HeaderMap::new();
        h.insert(REFERER, HeaderValue::from_str(raw_url).expect("hdr val"));
        let out = redact_headers(&h);
        let got = out.get("referer").expect("referer entry");
        assert!(
            got.contains("[REDACTED]@"),
            "expected [REDACTED]@ in {raw_url} -> {got}"
        );
        for tok in forbidden_tokens {
            assert!(!got.contains(tok), "leaked {tok} in {raw_url} -> {got}");
        }
    }

    assert_eq!(MAX_HEADER_BYTES, 16 * 1024);
    const {
        assert!(MAX_CONCURRENT_CONNECTIONS <= 1024);
    }

    let server = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn round52 server");
    let port = server.port();

    let cl_pipe_req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 5\r\n\r\nhelloGET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    let cl_pipe_resp = send_raw_http(port, cl_pipe_req.as_bytes()).await;
    assert_eq!(
        cl_pipe_resp.matches("HTTP/1.1 200 OK").count(),
        2,
        "expected two 200 OKs for CL:5 pipelined GET, got:\n{cl_pipe_resp}"
    );

    let mut delayed_cl_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect delayed CL get");
    delayed_cl_stream
        .write_all(
            format!(
                "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 5\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write delayed CL head");
    delayed_cl_stream
        .flush()
        .await
        .expect("flush delayed CL head");
    tokio::time::sleep(Duration::from_millis(35)).await;
    delayed_cl_stream
        .write_all(
            format!(
                "helloGET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write delayed CL body + pipe");
    delayed_cl_stream
        .flush()
        .await
        .expect("flush delayed CL body");
    let mut delayed_cl_out = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(2),
        delayed_cl_stream.read_to_end(&mut delayed_cl_out),
    )
    .await
    .expect("read delayed CL timeout")
    .expect("read delayed CL err");
    let delayed_cl_text = String::from_utf8_lossy(&delayed_cl_out);
    assert_eq!(
        delayed_cl_text.matches("HTTP/1.1 200 OK").count(),
        2,
        "expected two 200 OKs for delayed CL:5 GET + pipelined GET, got:\n{delayed_cl_text}"
    );

    let mut delayed_chunk_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect delayed chunked get");
    delayed_chunk_stream
        .write_all(
            format!(
                "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write delayed chunk part1");
    delayed_chunk_stream
        .flush()
        .await
        .expect("flush delayed chunk part1");
    tokio::time::sleep(Duration::from_millis(40)).await;
    delayed_chunk_stream
        .write_all(
            format!(
                "0\r\n\r\nGET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write delayed chunk part2");
    delayed_chunk_stream
        .flush()
        .await
        .expect("flush delayed chunk part2");
    let mut delayed_chunk_out = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(2),
        delayed_chunk_stream.read_to_end(&mut delayed_chunk_out),
    )
    .await
    .expect("read delayed chunk timeout")
    .expect("read delayed chunk err");
    let delayed_chunk_text = String::from_utf8_lossy(&delayed_chunk_out);
    assert_eq!(
        delayed_chunk_text.matches("HTTP/1.1 200 OK").count(),
        2,
        "expected two 200 OKs for >20ms delayed chunked GET + pipelined GET, got:\n{delayed_chunk_text}"
    );

    let trailer_prefix = "X-Pad: ";
    let ok_val_len = MAX_HEADER_BYTES - trailer_prefix.len() - 64;
    let ok_trailer = format!("{trailer_prefix}{}\r\n", "a".repeat(ok_val_len));
    let exact_trailer_req = format!(
        "POST /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n{ok_trailer}\r\n"
    );
    let exact_tr_resp = send_raw_http(port, exact_trailer_req.as_bytes()).await;
    assert!(
        exact_tr_resp.starts_with("HTTP/1.1 404") || exact_tr_resp.starts_with("HTTP/1.1 200"),
        "expected <16 KiB trailer to pass, got: {exact_tr_resp}"
    );
    let over_trailer = format!("{trailer_prefix}{}\r\n", "a".repeat(20 * 1024));
    let over_trailer_req = format!(
        "POST /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n{over_trailer}\r\n"
    );
    let over_tr_resp = send_raw_http(port, over_trailer_req.as_bytes()).await;
    assert!(
        over_tr_resp.starts_with("HTTP/1.1 400") || over_tr_resp.starts_with("HTTP/1.1 431"),
        "expected 400/431 for 20 KiB trailer, got: {over_tr_resp}"
    );

    for bad_chunk in ["\r\n", ";ext=1\r\n"] {
        let post_bad_chunk = send_raw_http(
            port,
            format!(
                "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{bad_chunk}"
            )
            .as_bytes(),
        )
        .await;
        assert!(
            post_bad_chunk.starts_with("HTTP/1.1 400"),
            "expected 400 on POST chunk-size {bad_chunk:?}, got: {post_bad_chunk}"
        );
        let get_bad_chunk = send_raw_http(
            port,
            format!(
                "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n{bad_chunk}GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await;
        assert_eq!(
            get_bad_chunk.matches("HTTP/1.1 200 OK").count(),
            1,
            "expected malformed chunk-size {bad_chunk:?} to close keep-alive, got:\n{get_bad_chunk}"
        );

        let mut delayed_bad_stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect delayed bad chunk");
        delayed_bad_stream
            .write_all(
                format!(
                    "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n"
                )
                .as_bytes(),
            )
            .await
            .expect("write delayed bad chunk part1");
        delayed_bad_stream.flush().await.expect("flush delayed bad");
        tokio::time::sleep(Duration::from_millis(30)).await;
        let _ = delayed_bad_stream
            .write_all(
                format!(
                    "{bad_chunk}GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await;
        let _ = delayed_bad_stream.flush().await;
        let mut delayed_bad_out = Vec::new();
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            delayed_bad_stream.read_to_end(&mut delayed_bad_out),
        )
        .await;
        let delayed_bad_text = String::from_utf8_lossy(&delayed_bad_out);
        assert_eq!(
            delayed_bad_text.matches("HTTP/1.1 200 OK").count(),
            1,
            "expected delayed malformed chunk-size {bad_chunk:?} to drop 2nd pipelined req, got:\n{delayed_bad_text}"
        );
    }

    let hdr_base = format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Pad: ");
    let hdr_20k = format!("{hdr_base}{}\r\n\r\n", "b".repeat(20 * 1024));
    let hdr_20k_resp = send_raw_http(port, hdr_20k.as_bytes()).await;
    assert!(
        hdr_20k_resp.starts_with("HTTP/1.1 431"),
        "expected 431 on single-write 20KiB header, got: {hdr_20k_resp}"
    );
    let mut split_hdr_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect split 20k header");
    let first_part = format!("{hdr_base}{}", "b".repeat(16 * 1024 - hdr_base.len() - 10));
    split_hdr_stream
        .write_all(first_part.as_bytes())
        .await
        .expect("write split 16k-10");
    split_hdr_stream.flush().await.expect("flush split 16k-10");
    tokio::time::sleep(Duration::from_millis(5)).await;
    let second_part = format!("{}\r\n\r\n", "b".repeat(4096));
    let _ = split_hdr_stream.write_all(second_part.as_bytes()).await;
    let _ = split_hdr_stream.flush().await;
    let mut split_hdr_out = Vec::new();
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        split_hdr_stream.read_to_end(&mut split_hdr_out),
    )
    .await;
    let split_hdr_text = String::from_utf8_lossy(&split_hdr_out);
    assert!(
        split_hdr_text.starts_with("HTTP/1.1 431"),
        "expected 431 on Complete >16384 split header, got: {split_hdr_text}"
    );

    server.shutdown().await;

    let (non_loop_client, non_loop_server) = tokio::io::duplex(1024);
    let state = Arc::new(
        ServerState::from_config(test_config(0, HostMode::Normal), 4317, None)
            .await
            .expect("state for non-loopback check"),
    );
    let (_sh_tx, sh_rx) = tokio::sync::watch::channel(false);
    let nl_task = tokio::spawn(handle_connection(
        non_loop_server,
        "203.0.113.5".parse().expect("parse non-loopback ip"),
        state,
        sh_rx,
    ));
    let mut nl_out = Vec::new();
    let mut nl_client = non_loop_client;
    tokio::time::timeout(Duration::from_secs(2), nl_client.read_to_end(&mut nl_out))
        .await
        .expect("non-loopback immediate 403 timeout")
        .expect("non-loopback read");
    let nl_text = String::from_utf8_lossy(&nl_out);
    assert!(
        nl_text.starts_with("HTTP/1.1 403") && nl_text.contains("Network access is off"),
        "expected immediate 403 before reading headers on non-loopback peer, got: {nl_text}"
    );
    let _ = nl_task.await;

    let lim_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind limited listener");
    let lim_port = lim_listener.local_addr().expect("lim addr").port();
    let lim_state = Arc::new(
        ServerState::from_config(test_config(0, HostMode::Normal), lim_port, None)
            .await
            .expect("lim state"),
    );
    let (lim_tx, lim_rx) = oneshot::channel::<()>();
    let lim_task = tokio::spawn(async move {
        let _ = serve_with_shutdown_limit(lim_listener, lim_state, 2, async {
            let _ = lim_rx.await;
        })
        .await;
    });

    let idle1 = TcpStream::connect(("127.0.0.1", lim_port))
        .await
        .expect("idle1");
    let idle2 = TcpStream::connect(("127.0.0.1", lim_port))
        .await
        .expect("idle2");
    tokio::time::sleep(Duration::from_millis(20)).await;
    let rejected_3rd = send_raw_http(
        lim_port,
        format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{lim_port}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        rejected_3rd.is_empty(),
        "expected 3rd concurrent connection above limit=2 to be shed, got: {rejected_3rd:?}"
    );
    drop(idle1);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let ok_after_release = send_raw_http(
        lim_port,
        format!(
            "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{lim_port}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        ok_after_release.starts_with("HTTP/1.1 200"),
        "expected 200 once slot freed, got: {ok_after_release}"
    );
    drop(idle2);
    let _ = lim_tx.send(());
    let _ = lim_task.await;
}

#[tokio::test]
async fn round53_grants_header_urls_upstream_err_ws_parity_proxy_chunk_timeout_and_accept_403() {
    for raw_path in [
        "/api/remote-image/grant-a%3Ffoo/other/grant-a",
        "/api/remote-image/grant-a%23bar/other/grant-a",
        "/api/remote-image/grant%09-a%3Ffoo/other/grant%0A-a%23bar",
        "/api/remote-image/grant-a/other/grant-a%3Ffoo",
    ] {
        let uri: http::Uri = raw_path.parse().expect("parse round53 grant uri");
        let redacted = redact_uri_path(&uri);
        assert!(
            !redacted.contains("grant-a") && redacted.contains("[REDACTED sha256:"),
            "leaked grant in {raw_path} -> {redacted}"
        );
    }

    let mut multi_hdrs = HeaderMap::new();
    multi_hdrs.insert(
        "content-location",
        HeaderValue::from_static("https://u1:p1@example.test/x"),
    );
    multi_hdrs.insert(
        "x-origin-url",
        HeaderValue::from_static("http:/u2:p2@example.test/y"),
    );
    multi_hdrs.insert(
        "x-zero-slash",
        HeaderValue::from_static("http:u3:p3@example.test/z"),
    );
    multi_hdrs.insert(
        "link",
        HeaderValue::from_static("<https://u4:p'4@example.test/a?token=sec4>; rel=\"next\""),
    );
    let mut tab_hdr_val = Vec::new();
    tab_hdr_val.extend_from_slice(b"//u5:p5@example.test");
    multi_hdrs.insert(
        "x-tab-scheme",
        HeaderValue::from_static("http:/\t/u6:p6@example.test/w"),
    );
    multi_hdrs.insert(
        "x-proto-tab",
        HeaderValue::from_bytes(&tab_hdr_val).expect("proto hdr"),
    );
    let redacted_multi = redact_headers(&multi_hdrs);
    for (k, forbidden) in [
        ("content-location", &["u1", "p1"][..]),
        ("x-origin-url", &["u2", "p2"][..]),
        ("x-zero-slash", &["u3", "p3"][..]),
        ("link", &["u4", "p'4", "sec4"][..]),
        ("x-tab-scheme", &["u6", "p6"][..]),
        ("x-proto-tab", &["u5", "p5"][..]),
    ] {
        let got = redacted_multi.get(k).expect("header key");
        assert!(
            got.contains("[REDACTED]"),
            "missing redaction in {k}: {got}"
        );
        for tok in forbidden {
            assert!(!got.contains(tok), "leaked {tok} in {k}: {got}");
        }
    }
    assert_eq!(
        redacted_multi.get("x-origin-url").map(String::as_str),
        Some("http:/[REDACTED]@example.test/y")
    );
    assert_eq!(
        redacted_multi.get("x-zero-slash").map(String::as_str),
        Some("http:[REDACTED]@example.test/z")
    );

    let err_msg = UpstreamTarget::parse("http://alice:s3cr3t@bad host:99999/p?token=tok99")
        .expect_err("reject bad upstream with userinfo")
        .to_string();
    assert!(
        !err_msg.contains("alice") && !err_msg.contains("s3cr3t") && !err_msg.contains("tok99")
    );
    assert!(err_msg.contains("[REDACTED]@bad host:99999"));
    let userinfo_err = UpstreamTarget::parse("http://alice:s3cr3t@127.0.0.1:4100")
        .expect_err("reject upstream URL with userinfo")
        .to_string();
    assert!(!userinfo_err.contains("alice") && !userinfo_err.contains("s3cr3t"));

    let accept_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind accept 403 listener");
    let accept_port = accept_listener.local_addr().expect("accept addr").port();
    let accept_state = Arc::new(
        ServerState::from_config(test_config(0, HostMode::Normal), accept_port, None)
            .await
            .expect("accept state"),
    );
    let accept_sem = Arc::new(tokio::sync::Semaphore::new(2));
    let (conn_res, accept_res) = tokio::join!(
        TcpStream::connect(("127.0.0.1", accept_port)),
        accept_listener.accept(),
    );
    let mut nl_client = conn_res.expect("connect accept 403");
    let (accepted_stream, _) = accept_res.expect("accept stream");
    let mut accept_join = tokio::task::JoinSet::new();
    dispatch_accepted_stream(
        accepted_stream,
        "203.0.113.9".parse().expect("parse non-loopback ip"),
        &accept_state,
        &accept_sem,
        &mut accept_join,
    );
    let mut nl_buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), nl_client.read_to_end(&mut nl_buf))
        .await
        .expect("read accept 403 timeout")
        .expect("read accept 403");
    while accept_join.join_next().await.is_some() {}
    let accept_403_text = String::from_utf8_lossy(&nl_buf).into_owned();
    assert!(
        accept_403_text.starts_with("HTTP/1.1 403")
            && accept_403_text.contains("Network access is off"),
        "expected listener-level 403 Network access is off, got: {accept_403_text}"
    );
    accept_state.release_lock();

    let upstream_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind proxy chunk timeout upstream");
    let upstream_port = upstream_listener.local_addr().expect("up addr").port();
    let (up_tx, mut up_rx) = oneshot::channel::<()>();
    let seen_paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_paths_srv = Arc::clone(&seen_paths);
    let upstream_task = tokio::spawn(async move {
        let mut join = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _ = &mut up_rx => break,
                accepted = upstream_listener.accept() => {
                    let Ok((mut conn, _)) = accepted else { break; };
                    let paths = Arc::clone(&seen_paths_srv);
                    join.spawn(async move {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 1024];
                        loop {
                            let Ok(n) = conn.read(&mut tmp).await else { return; };
                            if n == 0 {
                                return;
                            }
                            buf.extend_from_slice(&tmp[..n]);
                            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        let head = String::from_utf8_lossy(&buf);
                        let req_line = head.lines().next().unwrap_or("");
                        let path = req_line.split_whitespace().nth(1).unwrap_or("").to_string();
                        paths.lock().await.push(path.clone());
                        let body = format!("{{\"path\":\"{path}\"}}");
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = conn.write_all(resp.as_bytes()).await;
                        let _ = conn.flush().await;
                    });
                }
            }
        }
        join.abort_all();
    });

    let mut proxy_cfg = test_config(0, HostMode::Normal);
    proxy_cfg.legacy_upstream = Some(format!("http://127.0.0.1:{upstream_port}"));
    let proxy_srv = spawn_server(proxy_cfg, None)
        .await
        .expect("spawn round53 proxy server");
    let proxy_port = proxy_srv.port();

    let mut mid_chunk_stream = TcpStream::connect(("127.0.0.1", proxy_port))
        .await
        .expect("connect mid-chunk proxy");
    let smuggled_inner = b"20\r\n0\r\n\r\nGET /api/smuggled HTTP/1.1";
    let chunk_hex = format!("{:x}", smuggled_inner.len());
    let part1_prefix = format!(
        "GET /api/first-proxied HTTP/1.1\r\nHost: 127.0.0.1:{proxy_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n{chunk_hex}\r\n"
    );
    let mut part1 = part1_prefix.into_bytes();
    part1.extend_from_slice(&smuggled_inner[..12]);
    mid_chunk_stream
        .write_all(&part1)
        .await
        .expect("write mid-chunk part1");
    mid_chunk_stream
        .flush()
        .await
        .expect("flush mid-chunk part1");
    tokio::time::sleep(Duration::from_millis(80)).await;
    let mut part2 = smuggled_inner[12..].to_vec();
    part2.extend_from_slice(
        format!(
            "\r\n0\r\n\r\nGET /api/second-real HTTP/1.1\r\nHost: 127.0.0.1:{proxy_port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    );
    mid_chunk_stream
        .write_all(&part2)
        .await
        .expect("write mid-chunk part2");
    mid_chunk_stream
        .flush()
        .await
        .expect("flush mid-chunk part2");
    let mut mid_out = Vec::new();
    tokio::time::timeout(
        Duration::from_secs(2),
        mid_chunk_stream.read_to_end(&mut mid_out),
    )
    .await
    .expect("read mid-chunk proxy timeout")
    .expect("read mid-chunk proxy err");
    let mid_text = String::from_utf8_lossy(&mid_out);
    assert_eq!(
        mid_text.matches("HTTP/1.1 200 OK").count(),
        2,
        "expected two 200 OKs across delayed mid-chunk proxied GET, got:\n{mid_text}"
    );
    assert!(
        mid_text.contains("/api/first-proxied")
            && mid_text.contains("/api/second-real")
            && !mid_text.contains("/api/smuggled"),
        "unexpected paths in mid-chunk proxied response:\n{mid_text}"
    );
    let recorded = seen_paths.lock().await.clone();
    assert_eq!(
        recorded,
        vec![
            "/api/first-proxied".to_string(),
            "/api/second-real".to_string()
        ]
    );

    proxy_srv.shutdown().await;
    let _ = up_tx.send(());
    let _ = upstream_task.await;
}

#[tokio::test]
async fn round2_hyper_server_regressions() {
    use af_desk_server::server::serve_with_shutdown_limit;
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Notify;

    let up_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind round2 upstream");
    let up_port = up_listener
        .local_addr()
        .expect("round2 upstream addr")
        .port();
    let up_saw_te = Arc::new(AtomicUsize::new(0));
    let up_saw_te_clone = Arc::clone(&up_saw_te);
    let sse_disconnected = Arc::new(Notify::new());
    let sse_disconnected_clone = Arc::clone(&sse_disconnected);
    let ws_closed = Arc::new(Notify::new());
    let ws_closed_clone = Arc::clone(&ws_closed);
    let (up_tx, mut up_rx) = tokio::sync::watch::channel(false);

    let up_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = up_rx.changed() => break,
                accepted = up_listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { continue };
                    let saw_te = Arc::clone(&up_saw_te_clone);
                    let sse_disc = Arc::clone(&sse_disconnected_clone);
                    let ws_done = Arc::clone(&ws_closed_clone);
                    tokio::spawn(async move {
                        let Some((parts, _)) = test_read_http_request(&mut stream).await else {
                            return;
                        };
                        let path = parts.uri.to_string();
                        if path.starts_with("/api/compound-te") {
                            saw_te.fetch_add(1, Ordering::SeqCst);
                            let resp = Response::builder()
                                .status(StatusCode::OK)
                                .body(Full::new(Bytes::from_static(b"ok")))
                                .unwrap();
                            test_write_http_response(&mut stream, resp).await;
                            return;
                        }
                        if path.starts_with("/api/sse-disc") {
                            let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
                            let _ = stream.write_all(head).await;
                            let ev1 = b"data: first\n\n";
                            let _ = stream.write_all(format!("{:x}\r\n", ev1.len()).as_bytes()).await;
                            let _ = stream.write_all(ev1).await;
                            let _ = stream.write_all(b"\r\n").await;
                            let _ = stream.flush().await;
                            let mut buf = [0u8; 64];
                            loop {
                                match tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf)).await {
                                    Ok(Ok(0)) | Ok(Err(_)) => {
                                        sse_disc.notify_one();
                                        break;
                                    }
                                    Ok(Ok(_)) => continue,
                                    Err(_) => break,
                                }
                            }
                            return;
                        }
                        if path.starts_with("/ws") {
                            let raw_101 = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";
                            let _ = stream.write_all(raw_101).await;
                            let _ = stream.flush().await;
                            let mut buf = [0u8; 64];
                            loop {
                                match tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf)).await {
                                    Ok(Ok(0)) | Ok(Err(_)) => {
                                        ws_done.notify_one();
                                        break;
                                    }
                                    Ok(Ok(_)) => continue,
                                    Err(_) => break,
                                }
                            }
                            return;
                        }
                        let resp = Response::builder()
                            .status(StatusCode::OK)
                            .header("x-many-headers", "ok")
                            .body(Full::new(Bytes::from_static(b"{\"ok\":true}")))
                            .unwrap();
                        test_write_http_response(&mut stream, resp).await;
                    });
                }
            }
        }
    });

    let shadow_path = temp_path("round2-bh-shadow", "jsonl");
    let mut cfg = test_config(0, HostMode::BootHold);
    cfg.legacy_upstream = Some(format!("http://127.0.0.1:{up_port}"));
    cfg.shadow_log = Some(shadow_path.clone());
    let server = spawn_server(cfg, None).await.expect("spawn round2 server");
    let port = server.port();

    let te_raw = format!(
        "POST /api/compound-te HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: gzip, chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
    );
    let te_resp = send_raw_http(port, te_raw.as_bytes()).await;
    assert!(
        te_resp.starts_with("HTTP/1.1 501"),
        "expected 501 Not Implemented for compound Transfer-Encoding, got: {te_resp}"
    );
    assert!(te_resp.contains("not_implemented"));
    assert_eq!(up_saw_te.load(Ordering::SeqCst), 0);

    let bh_body = b"{\"prompt\":\"boot-hold-body-logged\"}";
    let bh_resp = send_http(
        port,
        Method::POST,
        "/api/af/start",
        &[
            (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
            (CONTENT_TYPE.as_str(), "application/json"),
        ],
        Some(bh_body),
    )
    .await;
    assert_eq!(bh_resp.status, 409);

    let mut many_headers_req = format!(
        "GET /api/many-headers HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\n"
    );
    for i in 0..150 {
        many_headers_req.push_str(&format!("X-Extra-{i}: {i}\r\n"));
    }
    many_headers_req.push_str("Connection: close\r\n\r\n");
    let many_resp = send_raw_http(port, many_headers_req.as_bytes()).await;
    assert!(
        many_resp.starts_with("HTTP/1.1 200 OK"),
        "expected 200 OK for >100 headers (limit 2000), got: {many_resp}"
    );

    let obs_chunk_req = [
        format!(
            "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nX-Obs: "
        )
        .as_bytes(),
        b"\x80\xff",
        b"\r\nTransfer-Encoding: chunked\r\n\r\n4000001\r\n",
    ]
    .concat();
    let obs_chunk_resp = send_raw_http(port, &obs_chunk_req).await;
    assert!(
        obs_chunk_resp.starts_with("HTTP/1.1 413"),
        "expected immediate 413 on obs-text header + 64 MiB chunk declaration, got: {obs_chunk_resp}"
    );

    let ext_pad = "a".repeat(320);
    let long_ext_req = format!(
        "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n4000001;ext={ext_pad}\r\n"
    );
    let long_ext_resp = send_raw_http(port, long_ext_req.as_bytes()).await;
    assert!(
        long_ext_resp.starts_with("HTTP/1.1 413"),
        "expected immediate 413 on >300-byte chunk extension + 64 MiB chunk declaration, got: {long_ext_resp}"
    );

    let mut sse_stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect pipelined sse");
    let mut pipelined_sse_req = format!(
        "GET /api/sse-disc HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\n\r\n"
    );
    let followup = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: keep-alive\r\n\r\n"
    );
    while pipelined_sse_req.len() < 32 * 1024 {
        pipelined_sse_req.push_str(&followup);
    }
    sse_stream
        .write_all(pipelined_sse_req.as_bytes())
        .await
        .expect("write pipelined sse");
    sse_stream.flush().await.expect("flush pipelined sse");
    let mut sse_buf = Vec::new();
    let mut tmp = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), sse_stream.read(&mut tmp))
            .await
            .expect("read pipelined sse timeout")
            .expect("read pipelined sse");
        assert!(n > 0);
        sse_buf.extend_from_slice(&tmp[..n]);
        if String::from_utf8_lossy(&sse_buf).contains("data: first\n\n") {
            break;
        }
    }
    drop(sse_stream);
    tokio::time::timeout(Duration::from_secs(2), sse_disconnected.notified())
        .await
        .expect("upstream SSE should disconnect promptly when >24 KiB pipelined client drops");

    server.shutdown().await;

    let shadow_lines = std::fs::read_to_string(&shadow_path).expect("read round2 shadow log");
    let expected_sha = af_desk_server::shadow_log::sha256_hex(bh_body);
    assert!(
        shadow_lines.contains(&format!("\"bodyBytes\":{}", bh_body.len()))
            && shadow_lines.contains(&expected_sha),
        "expected boot-hold shadow log to contain actual bodyBytes and bodySha256, got:\n{shadow_lines}"
    );
    let _ = std::fs::remove_file(&shadow_path);

    let mut limit_cfg = test_config(0, HostMode::Normal);
    let limit_lock_home = limit_cfg.lock_home.clone();
    limit_cfg.legacy_upstream = Some(format!("http://127.0.0.1:{up_port}"));
    let limit_listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind limit listener");
    let limit_port = limit_listener.local_addr().expect("limit addr").port();
    let limit_state = Arc::new(
        ServerState::from_config(limit_cfg, limit_port, None)
            .await
            .expect("build limit state"),
    );
    let (limit_stop_tx, limit_stop_rx) = tokio::sync::oneshot::channel::<()>();
    let limit_srv_task = tokio::spawn(async move {
        serve_with_shutdown_limit(limit_listener, limit_state, 1, async {
            let _ = limit_stop_rx.await;
        })
        .await
    });

    let mut ws_conn = TcpStream::connect(("127.0.0.1", limit_port))
        .await
        .expect("connect ws conn");
    let ws_req = format!(
        "GET /ws?token={TEST_TOKEN} HTTP/1.1\r\nHost: 127.0.0.1:{limit_port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws_conn
        .write_all(ws_req.as_bytes())
        .await
        .expect("write ws req");
    ws_conn.flush().await.expect("flush ws req");
    let mut ws_buf = Vec::new();
    let mut ws_tmp = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(2), ws_conn.read(&mut ws_tmp))
            .await
            .expect("ws 101 timeout")
            .expect("ws 101 read");
        assert!(n > 0);
        ws_buf.extend_from_slice(&ws_tmp[..n]);
        if ws_buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    assert!(String::from_utf8_lossy(&ws_buf).starts_with("HTTP/1.1 101"));

    let mut second_conn = TcpStream::connect(("127.0.0.1", limit_port))
        .await
        .expect("connect 2nd conn");
    let _ = second_conn
        .write_all(
            format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{limit_port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await;
    let mut second_buf = [0u8; 64];
    let second_res =
        tokio::time::timeout(Duration::from_secs(2), second_conn.read(&mut second_buf))
            .await
            .expect("2nd conn should be rejected immediately while WS tunnel holds permit");
    assert!(
        matches!(second_res, Ok(0) | Err(_)),
        "expected 2nd conn dropped while WS tunnel holds MAX_CONCURRENT_CONNECTIONS=1 permit, got: {second_res:?}"
    );

    let _ = limit_stop_tx.send(());
    tokio::time::timeout(Duration::from_secs(3), ws_closed.notified())
        .await
        .expect("WS tunnel should close on server shutdown");
    let limit_exit = tokio::time::timeout(Duration::from_secs(3), limit_srv_task)
        .await
        .expect("limit server should drain and exit")
        .expect("join limit server");
    assert!(limit_exit.is_ok());
    let _ = std::fs::remove_dir_all(&limit_lock_home);

    let _ = up_tx.send(true);
    let _ = up_task.await;
}

#[tokio::test]
async fn per_launch_secret_localhost_isolates_cookie_and_sets_referrer_policy() {
    let web_dir = temp_path("f4c-web", "dir");
    std::fs::create_dir_all(&web_dir).expect("mkdir web_dir");
    std::fs::write(
        web_dir.join("index.html"),
        "<!doctype html><html><body>ok</body></html>",
    )
    .expect("write index.html");
    let mut cfg_a = test_config(0, HostMode::Normal);
    cfg_a.web_dir = Some(web_dir.clone());
    let srv_a = spawn_server(cfg_a, None).await.expect("spawn server A");
    let srv_b = spawn_server(test_config(0, HostMode::Normal), None)
        .await
        .expect("spawn server B");
    assert_ne!(srv_a.ui_host(), srv_b.ui_host());
    assert!(srv_a.ui_host().ends_with(".localhost"));
    assert!(srv_a.ui_launch_url().starts_with(&format!(
        "http://{}:{}/?token=",
        srv_a.ui_host(),
        srv_a.port()
    )));

    let port = srv_a.port();
    let ui_host = srv_a.ui_host().to_string();
    let ui_host_port = format!("{ui_host}:{port}");

    for loopback_host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ] {
        let redir = send_http(
            port,
            Method::GET,
            &format!("/?token={TEST_TOKEN}"),
            &[(HOST.as_str(), &loopback_host)],
            None,
        )
        .await;
        assert_eq!(redir.status, 302, "expected 302 for {loopback_host}");
        assert!(
            redir.headers.get(SET_COOKIE).is_none(),
            "cookie must never be issued on {loopback_host}"
        );
        assert_eq!(
            redir.headers.get(LOCATION).and_then(|v| v.to_str().ok()),
            Some(format!("http://{ui_host_port}/?token={TEST_TOKEN}").as_str())
        );
        assert_eq!(
            redir
                .headers
                .get("referrer-policy")
                .and_then(|v| v.to_str().ok()),
            Some("no-referrer")
        );
    }

    let api_query_127 = send_http(
        port,
        Method::GET,
        &format!("/api/host/status?token={TEST_TOKEN}"),
        &[],
        None,
    )
    .await;
    assert_eq!(api_query_127.status, 200);
    assert!(api_query_127.headers.get(SET_COOKIE).is_none());

    let ui_login = send_http(
        port,
        Method::GET,
        &format!("/?token={TEST_TOKEN}"),
        &[(HOST.as_str(), &ui_host_port)],
        None,
    )
    .await;
    assert_eq!(ui_login.status, 302);
    assert_eq!(
        ui_login.headers.get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/")
    );
    assert_eq!(
        ui_login
            .headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    let set_cookie = ui_login
        .headers
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("set-cookie on secret localhost");
    assert_eq!(
        set_cookie,
        format!("codeden_token_{port}={TEST_TOKEN}; Path=/; HttpOnly; SameSite=Strict")
    );
    let cookie_pair = format!("codeden_token_{port}={TEST_TOKEN}");

    let evil_loopback = send_http(
        port,
        Method::GET,
        &format!("//evil.com/?token={TEST_TOKEN}"),
        &[(HOST.as_str(), &format!("127.0.0.1:{port}"))],
        None,
    )
    .await;
    assert_eq!(evil_loopback.status, 302);
    assert!(evil_loopback.headers.get(SET_COOKIE).is_none());
    assert_eq!(
        evil_loopback
            .headers
            .get(LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some(format!("http://{ui_host_port}/evil.com/?token={TEST_TOKEN}").as_str())
    );

    let evil_ui = send_http(
        port,
        Method::GET,
        &format!("//evil.com/?token={TEST_TOKEN}"),
        &[(HOST.as_str(), &ui_host_port)],
        None,
    )
    .await;
    assert_eq!(evil_ui.status, 302);
    assert_eq!(
        evil_ui.headers.get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/evil.com/")
    );
    assert_ne!(
        evil_ui.headers.get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("//evil.com/")
    );

    let ui_page = send_http(
        port,
        Method::GET,
        "/",
        &[
            (HOST.as_str(), &ui_host_port),
            (COOKIE.as_str(), &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(ui_page.status, 200);
    assert_eq!(
        ui_page
            .headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert!(
        ui_page
            .headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains(&format!("ws://{ui_host_port}")))
    );

    let ui_origin_ok = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (HOST.as_str(), &ui_host_port),
            (ORIGIN.as_str(), &format!("http://{ui_host_port}")),
            (COOKIE.as_str(), &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(ui_origin_ok.status, 200);

    for bad_host in [
        format!("other.localhost:{port}"),
        format!(
            "{}.localhost:{port}",
            srv_b.ui_host().trim_end_matches(".localhost")
        ),
        format!("{ui_host}:{}", port.saturating_add(1)),
        ui_host.clone(),
    ] {
        let res = send_http(
            port,
            Method::GET,
            "/api/host/status",
            &[(HOST.as_str(), &bad_host), (COOKIE.as_str(), &cookie_pair)],
            None,
        )
        .await;
        assert_eq!(res.status, 403, "expected 403 for host {bad_host}");
        assert_eq!(String::from_utf8_lossy(&res.body), "Forbidden host");
    }

    let bad_origin = send_http(
        port,
        Method::GET,
        "/api/host/status",
        &[
            (HOST.as_str(), &ui_host_port),
            (ORIGIN.as_str(), &format!("http://other.localhost:{port}")),
            (COOKIE.as_str(), &cookie_pair),
        ],
        None,
    )
    .await;
    assert_eq!(bad_origin.status, 403);
    assert_eq!(
        String::from_utf8_lossy(&bad_origin.body),
        "Forbidden origin"
    );

    for non_ui_host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ] {
        let cookie_refused = send_http(
            port,
            Method::GET,
            "/api/host/status",
            &[
                (HOST.as_str(), &non_ui_host),
                (COOKIE.as_str(), &cookie_pair),
            ],
            None,
        )
        .await;
        assert_eq!(
            cookie_refused.status, 401,
            "cookie auth must be refused on {non_ui_host}"
        );

        let bearer_ok = send_http(
            port,
            Method::GET,
            "/api/host/status",
            &[
                (HOST.as_str(), &non_ui_host),
                (AUTHORIZATION.as_str(), &format!("Bearer {TEST_TOKEN}")),
            ],
            None,
        )
        .await;
        assert_eq!(
            bearer_ok.status, 200,
            "bearer auth must still work on {non_ui_host}"
        );
    }

    srv_a.shutdown().await;
    srv_b.shutdown().await;
    let _ = std::fs::remove_dir_all(&web_dir);
}

#[cfg(unix)]
struct RunningDesk {
    child: std::process::Child,
    _stdout: BufReader<std::process::ChildStdout>,
    home: PathBuf,
}

#[cfg(unix)]
impl Drop for RunningDesk {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[cfg(unix)]
impl RunningDesk {
    fn start(tag: &str, extra_args: &[&str]) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let home = temp_path(tag, "dir");
        let data_dir = home.join("data");
        std::fs::create_dir_all(&data_dir).expect("create data dir");
        let af = home.join("af");
        std::fs::write(
            &af,
            format!(
                "#!/bin/sh\nif [ \"$1\" = state-root ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\n[ \"$1\" = reconcile ] || exit 1\necho \"$*\" >> '{log}'\nexit 3\n",
                state_root = home.join("state-root").display(),
                log = home.join("reconcile-calls").display()
            ),
        )
        .expect("write fake af");
        std::fs::set_permissions(&af, std::fs::Permissions::from_mode(0o755)).expect("chmod af");
        std::fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af } }).to_string(),
        )
        .expect("write tools.lock.json");
        let token_path = home.join("token.txt");
        write_token_file(&token_path, &format!("{TEST_TOKEN}\n"));
        std::fs::write(home.join("mode.txt"), "normal\n").expect("write mode file");

        let mut child = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ))
        .current_dir(&home)
        .env("HOME", &home)
        .env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env_remove("AF_BIN")
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .env_remove("AFDESK_HEADLESS_HOST")
        .env("AFDESK_TEST_RECONCILE_INTERVAL_MS", "50")
        .args(["--port", "0", "--host", "127.0.0.1", "--token-file"])
        .arg(&token_path)
        .arg("--lock-home")
        .arg(&home)
        .arg("--data-dir")
        .arg(&data_dir)
        .args(extra_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
        let mut stdout = BufReader::new(child.stdout.take().expect("capture stdout"));
        let mut ready = String::new();
        let read = stdout.read_line(&mut ready);
        let desk = Self {
            child,
            _stdout: stdout,
            home,
        };
        read.expect("read ready line");
        let ready: Value = serde_json::from_str(ready.trim()).expect("parse ready line");
        assert!(ready["port"].as_u64().is_some_and(|port| port > 0));
        desk
    }

    fn reconcile_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.home.join("reconcile-calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[cfg(unix)]
#[test]
fn desktop_server_keeps_reconciling_by_itself_and_leaves_headless_hosts_to_their_timer() {
    let headless = RunningDesk::start(
        "reconcile-headless",
        &[
            "--headless-host",
            "--host-mode-file",
            "mode.txt",
            "--attach-port",
            "0",
        ],
    );
    let mut desktop = RunningDesk::start("reconcile-desktop", &[]);

    let deadline = Instant::now() + Duration::from_secs(90);
    while desktop.reconcile_calls().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    let calls = desktop.reconcile_calls();
    assert!(!calls.is_empty(), "{calls:?}");
    assert!(
        calls
            .iter()
            .all(|call| call == "reconcile --all --timeout 5"),
        "{calls:?}"
    );
    assert!(desktop.child.try_wait().expect("poll desktop").is_none());
    assert_eq!(headless.reconcile_calls(), Vec::<String>::new());
}
