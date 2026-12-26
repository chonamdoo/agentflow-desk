#[path = "personal_host.rs"]
pub mod host;
use super::support::http_req_with_bearer;
use af_desk_server::server::RunningServer;
pub use host::{TOKEN, spawn_test_server, temp_root};
use hyper::{Method, StatusCode};

use serde_json::{Value, json};

use tokio::net::TcpStream;
use url::Url;

pub async fn post(s: &RunningServer, cid: &str, action: &str, body: Value) -> (StatusCode, Value) {
    http_req_with_bearer(
        s.port(),
        Method::POST,
        &format!("/api/connectors/{cid}/oauth/{action}"),
        TOKEN,
        Some(body),
    )
    .await
    .unwrap()
}

pub async fn start(s: &RunningServer, cid: &str, remember: bool) -> Value {
    let (status, data) = post(
        s,
        cid,
        "start",
        json!({"kind":"gmail","personal":true,"clientId":"test-client","rememberSecrets":remember}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let url = Url::parse(data["authorizeUrl"].as_str().unwrap()).unwrap();
    assert!(
        url.query_pairs()
            .any(|(k, v)| k == "code_challenge_method" && v == "S256")
    );
    assert!(data["session"].is_string());
    assert!(!url.as_str().contains(data["session"].as_str().unwrap()));
    data
}

pub async fn callback(data: &Value, state: &str, code: &str) -> StatusCode {
    send_return(data, &format!("state={state}&code={code}")).await
}
pub async fn send_return(data: &Value, query: &str) -> StatusCode {
    let url = Url::parse(data["redirectUri"].as_str().unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    let port = url.port().unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut send, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    let req = http::Request::get(format!("{}?{query}", url.path()))
        .header("host", format!("127.0.0.1:{port}"))
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .unwrap();
    send.send_request(req).await.unwrap().status()
}

pub fn completion(start: &Value) -> Value {
    json!({"personal":true,"state":start["state"],"session":start["session"]})
}

pub async fn connect(
    s: &RunningServer,
    cid: &str,
    code: &str,
    remember: bool,
) -> (StatusCode, Value) {
    let flow = start(s, cid, remember).await;
    assert_eq!(
        callback(&flow, flow["state"].as_str().unwrap(), code).await,
        StatusCode::OK
    );
    let result = post(s, cid, "complete", completion(&flow)).await;
    assert_eq!(
        post(s, cid, "complete", completion(&flow)).await.0,
        StatusCode::CONFLICT
    );
    assert!(!result.1.to_string().contains("MOCK_"));
    result
}

pub async fn link(s: &RunningServer, cid: &str, code: &str, remember: bool) -> Value {
    let (status, data) = connect(s, cid, code, remember).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    assert_eq!(data["remembered"], remember);
    assert_eq!(data["scopes"][0], "openid");
    assert!(data["connectionId"].is_string());
    json!({"connectionId":data["connectionId"]})
}
