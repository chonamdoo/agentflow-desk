use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use af_desk_server::routes_batch3::mobile_parity::{ApnsConfig, FcmConfig, PushConfig};
use af_desk_server::server::RunningServer;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub type CapturedPushes = Arc<Mutex<Vec<(String, Value)>>>;

pub async fn capture_pushes(
    server: &RunningServer,
    root: &Path,
) -> (CapturedPushes, JoinHandle<()>) {
    let captured: CapturedPushes = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock push");
    let push_port = listener.local_addr().expect("addr").port();
    let captured_srv = Arc::clone(&captured);
    let mock_task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let cap = Arc::clone(&captured_srv);
            tokio::spawn(async move {
                let svc = service_fn(move |req: Request<hyper::body::Incoming>| {
                    let cap_inner = Arc::clone(&cap);
                    async move {
                        let path = req.uri().path().to_string();
                        let body = req
                            .into_body()
                            .collect()
                            .await
                            .map(|b| b.to_bytes())
                            .unwrap_or_default();
                        if path == "/oauth/token" {
                            let body_json = json!({
                                "access_token": "mock-fcm-access-token",
                                "expires_in": 3600
                            })
                            .to_string();
                            return Ok::<_, hyper::Error>(Response::new(Full::new(Bytes::from(
                                body_json,
                            ))));
                        }
                        let val: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        let gone = path == "/3/device/apns-gone-410";
                        if let Ok(mut list) = cap_inner.lock() {
                            list.push((path, val));
                        }
                        if gone {
                            let resp = Response::builder()
                                .status(StatusCode::GONE)
                                .body(Full::new(Bytes::from(r#"{"reason":"Unregistered"}"#)))
                                .expect("410 resp");
                            return Ok(resp);
                        }
                        Ok(Response::new(Full::new(Bytes::from("{}"))))
                    }
                });
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    let ec_raw = root.join("apns_raw.pem");
    let ec_p8 = root.join("apns.p8");
    assert!(
        Command::new("openssl")
            .args([
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out"
            ])
            .arg(&ec_raw)
            .status()
            .expect("ecparam")
            .success()
    );
    assert!(
        Command::new("openssl")
            .args(["pkcs8", "-topk8", "-nocrypt", "-in"])
            .arg(&ec_raw)
            .arg("-out")
            .arg(&ec_p8)
            .status()
            .expect("pkcs8")
            .success()
    );

    let rsa_key = root.join("fcm_rsa.pem");
    assert!(
        Command::new("openssl")
            .args([
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
                "-out",
            ])
            .arg(&rsa_key)
            .status()
            .expect("rsa")
            .success()
    );
    let rsa_pem = fs::read_to_string(&rsa_key).expect("rsa pem");
    let sa_path = root.join("fcm-sa.json");
    fs::write(
        &sa_path,
        json!({
            "client_email": "push@agentflow.iam.gserviceaccount.com",
            "private_key": rsa_pem,
            "project_id": "agentflow-push-test",
        })
        .to_string(),
    )
    .expect("write sa");

    server.set_mobile_push_config_override(Some(PushConfig {
        apns: Some(ApnsConfig {
            key_path: ec_p8.display().to_string(),
            key_id: "APNSKEY1".to_string(),
            team_id: "TEAMID1".to_string(),
            topic: "ai.agentflow.ios".to_string(),
            sandbox: false,
            base_url_override: Some(format!("http://127.0.0.1:{push_port}")),
        }),
        fcm: Some(FcmConfig {
            service_account_path: sa_path.display().to_string(),
            token_url_override: Some(format!("http://127.0.0.1:{push_port}/oauth/token")),
            send_url_override: Some(format!("http://127.0.0.1:{push_port}/fcm/send")),
        }),
    }));

    (captured, mock_task)
}
