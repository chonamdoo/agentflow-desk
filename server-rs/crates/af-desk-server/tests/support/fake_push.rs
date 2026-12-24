use std::convert::Infallible;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_server::routes_batch3::mobile_parity::{ApnsConfig, FcmConfig, PushConfig};
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::{Value, json};
use tokio::net::TcpListener;

pub type Pushes = Arc<Mutex<Vec<(String, Value)>>>;

pub async fn start_fake_push(dir: &Path, release_held: Arc<AtomicBool>) -> (PushConfig, Pushes) {
    let pushes = Pushes::default();
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind fake push");
    let port = listener.local_addr().expect("addr").port();
    let seen = Arc::clone(&pushes);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (seen, release_held) = (Arc::clone(&seen), Arc::clone(&release_held));
            tokio::spawn(async move {
                let service = service_fn(move |request: Request<hyper::body::Incoming>| {
                    let (seen, release_held) = (Arc::clone(&seen), Arc::clone(&release_held));
                    async move { Ok::<_, Infallible>(answer(request, &seen, &release_held).await) }
                });
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    (push_config(dir, port), pushes)
}

async fn answer(
    request: Request<hyper::body::Incoming>,
    seen: &Pushes,
    release_held: &AtomicBool,
) -> Response<Full<Bytes>> {
    let path = request.uri().path().to_string();
    let body = request
        .into_body()
        .collect()
        .await
        .map(|body| body.to_bytes())
        .unwrap_or_default();
    if path == "/oauth/token" {
        let token = json!({ "access_token": "mock-fcm-access-token", "expires_in": 3600 });
        return Response::new(Full::new(Bytes::from(token.to_string())));
    }
    let gone = path == "/3/device/apns-gone-410";
    let held = path.starts_with("/3/device/apns-held");
    seen.lock()
        .expect("pushes")
        .push((path, serde_json::from_slice(&body).unwrap_or(Value::Null)));
    while held && !release_held.load(Ordering::Acquire) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if gone {
        return Response::builder()
            .status(StatusCode::GONE)
            .body(Full::new(Bytes::from(r#"{"reason":"Unregistered"}"#)))
            .expect("410 response");
    }
    Response::new(Full::new(Bytes::from("{}")))
}

fn push_config(dir: &Path, port: u16) -> PushConfig {
    let path = |name: &str| dir.join(name).display().to_string();
    let (ec_raw, ec_p8, rsa) = (path("apns_raw.pem"), path("apns.p8"), path("fcm_rsa.pem"));
    openssl(&[
        "ecparam",
        "-name",
        "prime256v1",
        "-genkey",
        "-noout",
        "-out",
        &ec_raw,
    ]);
    openssl(&[
        "pkcs8", "-topk8", "-nocrypt", "-in", &ec_raw, "-out", &ec_p8,
    ]);
    openssl(&[
        "genpkey",
        "-algorithm",
        "RSA",
        "-pkeyopt",
        "rsa_keygen_bits:2048",
        "-out",
        &rsa,
    ]);
    let service_account = path("fcm-sa.json");
    fs::write(
        &service_account,
        json!({
            "client_email": "push@agentflow.iam.gserviceaccount.com",
            "private_key": fs::read_to_string(&rsa).expect("rsa pem"),
            "project_id": "agentflow-push-test",
        })
        .to_string(),
    )
    .expect("write service account");
    PushConfig {
        apns: Some(ApnsConfig {
            key_path: ec_p8,
            key_id: "APNSKEY1".to_string(),
            team_id: "TEAMID1".to_string(),
            topic: "ai.agentflow.ios".to_string(),
            sandbox: false,
            base_url_override: Some(format!("http://127.0.0.1:{port}")),
        }),
        fcm: Some(FcmConfig {
            service_account_path: service_account,
            token_url_override: Some(format!("http://127.0.0.1:{port}/oauth/token")),
            send_url_override: Some(format!("http://127.0.0.1:{port}/fcm/send")),
        }),
    }
}

fn openssl(args: &[&str]) {
    let done = Command::new("openssl").args(args).output();
    assert!(
        done.expect("openssl").status.success(),
        "openssl {}",
        args[0]
    );
}
