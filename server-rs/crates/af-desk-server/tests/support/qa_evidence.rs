use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

pub const QA_SUMMARY_JSON: &[u8] = b"{\"status\":\"done\"}";
pub const QA_REPORT_HTML: &[u8] = b"<p>qa report</p>";

pub async fn upload_qa_evidence(
    port: u16,
    token: &str,
    request_id: &str,
    platform: &str,
    attempt: i64,
) {
    for (artifact_id, content_type, body) in [
        ("summary.json", "application/json", QA_SUMMARY_JSON),
        ("report.html", "text/html", QA_REPORT_HTML),
    ] {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method("PUT")
            .uri(format!(
                "/api/qa-node/jobs/{request_id}/{platform}/{attempt}/artifacts/{artifact_id}"
            ))
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", content_type)
            .body(Full::new(bytes::Bytes::from_static(body)))
            .expect("build evidence upload");
        let resp = sender
            .send_request(req)
            .await
            .expect("send evidence upload");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect evidence upload")
            .to_bytes();
        assert_eq!(
            status,
            StatusCode::OK,
            "evidence upload {artifact_id}: {}",
            String::from_utf8_lossy(&raw)
        );
    }
}
