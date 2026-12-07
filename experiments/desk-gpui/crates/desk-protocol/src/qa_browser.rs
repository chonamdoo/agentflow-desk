use reqwest::Method;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::qa::QaPlatform;

const SESSIONS: &str = "api/qa/browser/sessions";
const DEVICES: &str = "api/qa/mobile/devices";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaBrowserPreset {
    #[default]
    Desktop,
    Iphone,
    Android,
    Tablet,
}

impl QaBrowserPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Iphone => "iphone",
            Self::Android => "android",
            Self::Tablet => "tablet",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserSessionSummary {
    pub session_id: String,
    pub url: String,
    pub title: String,
    pub preset: String,
    pub width: u32,
    pub height: u32,
    pub is_mobile: bool,
    pub console_error_count: usize,
    pub network_error_count: usize,
    pub frame_seq: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserSessionsResponse {
    pub browser_available: bool,
    pub browser_path: Option<String>,
    pub sessions: Vec<QaBrowserSessionSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserCreateRequest {
    pub url: Option<String>,
    pub preset: Option<String>,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QaBrowserSessionResponse {
    pub session: QaBrowserSessionSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QaBrowserNavigateRequest {
    pub url: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QaBrowserViewportRequest {
    pub preset: QaBrowserPreset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaBrowserInputKind {
    Click,
    Wheel,
    Text,
    Key,
    Back,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaBrowserInput {
    pub kind: QaBrowserInputKind,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub delta_y: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
}

impl QaBrowserInput {
    pub fn new(kind: QaBrowserInputKind) -> Self {
        Self {
            kind,
            x: None,
            y: None,
            delta_y: None,
            text: None,
            key: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserConsoleEntry {
    pub level: String,
    pub text: String,
    pub ts_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserNetworkError {
    pub url: String,
    pub error_text: String,
    pub status: Option<u16>,
    pub ts_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserDiagnostics {
    pub session: QaBrowserSessionSummary,
    pub console: Vec<QaBrowserConsoleEntry>,
    pub network_errors: Vec<QaBrowserNetworkError>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserAssertRequest {
    pub text_contains: Option<String>,
    pub selector_visible: Option<String>,
    pub no_console_errors: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QaBrowserCheck {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserAssertResponse {
    pub passed: bool,
    pub is_af_run_done: bool,
    pub checks: Vec<QaBrowserCheck>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaBrowserCloseResponse {
    pub closed: bool,
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaMobileDevice {
    pub platform: QaPlatform,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub can_touch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch_blocked_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QaMobileDevicesResponse {
    pub devices: Vec<QaMobileDevice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaMobileInputKind {
    Tap,
    Text,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QaMobileInput {
    pub kind: QaMobileInputKind,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QaMobileInputResponse {
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaMobileBootResponse {
    pub ok: bool,
    pub platform: Option<QaPlatform>,
    pub device_id: String,
    pub booting: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QaMobileShutdownResponse {
    pub ok: bool,
    pub platform: Option<QaPlatform>,
    pub device_id: String,
    pub shutdown: bool,
}

impl DeskClient {
    pub async fn list_qa_browser_sessions(&self) -> Result<QaBrowserSessionsResponse, DeskError> {
        self.get_json(SESSIONS).await
    }

    pub async fn create_qa_browser_session(
        &self,
        request: &QaBrowserCreateRequest,
    ) -> Result<QaBrowserSessionResponse, DeskError> {
        self.post_url_json(self.config().http_url(SESSIONS)?, request)
            .await
    }

    pub async fn navigate_qa_browser(
        &self,
        session_id: &str,
        request: &QaBrowserNavigateRequest,
    ) -> Result<QaBrowserSessionResponse, DeskError> {
        self.post_url_json(self.browser_url(session_id, &["navigate"])?, request)
            .await
    }

    pub async fn set_qa_browser_viewport(
        &self,
        session_id: &str,
        request: &QaBrowserViewportRequest,
    ) -> Result<QaBrowserSessionResponse, DeskError> {
        self.post_url_json(self.browser_url(session_id, &["viewport"])?, request)
            .await
    }

    pub async fn send_qa_browser_input(
        &self,
        session_id: &str,
        request: &QaBrowserInput,
    ) -> Result<QaBrowserSessionResponse, DeskError> {
        self.post_url_json(self.browser_url(session_id, &["input"])?, request)
            .await
    }

    pub async fn get_qa_browser_screenshot(&self, session_id: &str) -> Result<Vec<u8>, DeskError> {
        self.get_bytes(self.browser_url(session_id, &["screenshot"])?.path())
            .await
    }

    pub async fn get_qa_browser_diagnostics(
        &self,
        session_id: &str,
    ) -> Result<QaBrowserDiagnostics, DeskError> {
        self.get_url_json(self.browser_url(session_id, &["diagnostics"])?)
            .await
    }

    pub async fn assert_qa_browser(
        &self,
        session_id: &str,
        request: &QaBrowserAssertRequest,
    ) -> Result<QaBrowserAssertResponse, DeskError> {
        self.post_url_json(self.browser_url(session_id, &["assert"])?, request)
            .await
    }

    pub async fn close_qa_browser_session(
        &self,
        session_id: &str,
    ) -> Result<QaBrowserCloseResponse, DeskError> {
        let url = self.browser_url(session_id, &[])?;
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn list_qa_mobile_devices(&self) -> Result<QaMobileDevicesResponse, DeskError> {
        self.get_json(DEVICES).await
    }

    pub async fn get_qa_mobile_screenshot(
        &self,
        platform: QaPlatform,
        device_id: &str,
    ) -> Result<Vec<u8>, DeskError> {
        self.get_bytes(self.mobile_url(platform, device_id, "screenshot")?.path())
            .await
    }

    pub async fn send_qa_mobile_input(
        &self,
        platform: QaPlatform,
        device_id: &str,
        request: &QaMobileInput,
    ) -> Result<QaMobileInputResponse, DeskError> {
        self.post_url_json(self.mobile_url(platform, device_id, "input")?, request)
            .await
    }

    pub async fn boot_mobile_device(
        &self,
        platform: QaPlatform,
        device_id: &str,
    ) -> Result<QaMobileBootResponse, DeskError> {
        let url = self.mobile_url(platform, device_id, "boot")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn shutdown_mobile_device(
        &self,
        platform: QaPlatform,
        device_id: &str,
    ) -> Result<QaMobileShutdownResponse, DeskError> {
        let url = self.mobile_url(platform, device_id, "shutdown")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    fn browser_url(&self, session_id: &str, tail: &[&str]) -> Result<Url, DeskError> {
        self.qa_browser_url(
            SESSIONS,
            std::iter::once(session_id).chain(tail.iter().copied()),
        )
    }

    fn mobile_url(
        &self,
        platform: QaPlatform,
        device_id: &str,
        action: &str,
    ) -> Result<Url, DeskError> {
        self.qa_browser_url(DEVICES, [platform.as_str(), device_id, action])
    }

    fn qa_browser_url<'a>(
        &self,
        base_path: &str,
        segments: impl IntoIterator<Item = &'a str>,
    ) -> Result<Url, DeskError> {
        let mut url = self.config().http_url(base_path)?;
        let mut path = url
            .path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("QA URL cannot be a base".to_string()))?;
        for segment in segments {
            if segment.trim().is_empty()
                || matches!(segment, "." | "..")
                || segment.contains(['/', '\\', '\0'])
            {
                return Err(DeskError::InvalidConfig(
                    "Invalid QA path segment".to_string(),
                ));
            }
            path.push(segment);
        }
        drop(path);
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use crate::config::DeskConfig;

    use super::*;

    const PNG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 0, 255];

    struct Exchange {
        request_line: &'static str,
        request: Option<Value>,
        response: Vec<u8>,
        content_type: &'static str,
        status: &'static str,
    }

    impl Exchange {
        fn json(request_line: &'static str, request: Option<Value>, response: Value) -> Self {
            Self {
                request_line,
                request,
                response: serde_json::to_vec(&response).unwrap(),
                content_type: "application/json",
                status: "200 OK",
            }
        }

        fn png(request_line: &'static str) -> Self {
            Self {
                request_line,
                request: None,
                response: PNG.to_vec(),
                content_type: "image/png",
                status: "200 OK",
            }
        }

        async fn serve(self, mut stream: TcpStream) {
            let (headers, body) = read_request(&mut stream).await;
            assert_eq!(
                headers.lines().next(),
                Some(format!("{} HTTP/1.1", self.request_line).as_str())
            );
            let lower_headers = headers.to_ascii_lowercase();
            assert!(lower_headers.contains("\r\nauthorization: bearer qa-test"));
            if self.content_type == "image/png" {
                assert!(lower_headers.contains("\r\naccept: image/png"));
            }
            if let Some(expected) = self.request {
                assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
            } else {
                assert!(body.is_empty());
            }
            let response_headers = format!(
                "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                self.status,
                self.content_type,
                self.response.len(),
            );
            stream.write_all(response_headers.as_bytes()).await.unwrap();
            stream.write_all(&self.response).await.unwrap();
        }
    }

    async fn read_request(stream: &mut TcpStream) -> (String, Vec<u8>) {
        let mut request = Vec::new();
        let body_start = loop {
            assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
            if let Some(end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let headers = String::from_utf8(request[..body_start].to_vec()).unwrap();
        let body_len = headers
            .to_ascii_lowercase()
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |len| len.parse::<usize>().unwrap());
        while request.len() < body_start + body_len {
            assert_ne!(stream.read_buf(&mut request).await.unwrap(), 0);
        }
        (headers, request.split_off(body_start))
    }

    async fn client_for(exchanges: Vec<Exchange>) -> (DeskClient, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for exchange in exchanges {
                let (stream, _) = listener.accept().await.unwrap();
                exchange.serve(stream).await;
            }
        });
        let client =
            DeskClient::new(DeskConfig::new(format!("http://{addr}"), "qa-test").unwrap()).unwrap();
        (client, server)
    }

    #[tokio::test]
    async fn browser_routes_match_the_wire_contract() {
        let summary = json!({
            "sessionId": "s?1", "url": "https://example.test", "title": "Example",
            "preset": "iphone", "width": 393, "height": 852, "isMobile": true,
            "consoleErrorCount": 1, "networkErrorCount": 2, "frameSeq": 123
        });
        let envelope = json!({ "session": summary });
        let diagnostics = json!({
            "session": summary,
            "console": [{ "level": "error", "text": "console error", "tsMs": 11 }],
            "networkErrors": [
                { "url": "https://example.test/1", "errorText": "HTTP 404", "status": 404, "tsMs": 12 },
                { "url": "https://example.test/2", "errorText": "load failed", "status": null, "tsMs": 13 }
            ],
        });
        let assertion = json!({
            "passed": false, "isAfRunDone": false,
            "checks": [{ "name": "noConsoleErrors", "passed": false, "detail": "1 error" }]
        });
        let list = json!({ "browserAvailable": true, "browserPath": "/bin/browser", "sessions": [summary] });
        let closed = json!({ "closed": true, "sessionId": "s?1" });

        let (client, server) = client_for(vec![
            Exchange::json("GET /api/qa/browser/sessions", None, list.clone()),
            Exchange::json(
                "POST /api/qa/browser/sessions",
                Some(json!({ "url": null, "preset": "iphone", "projectId": "project-1" })),
                envelope.clone(),
            ),
            Exchange::json(
                "POST /api/qa/browser/sessions/s%3F1/navigate",
                Some(json!({ "url": "https://example.test" })),
                envelope.clone(),
            ),
            Exchange::json(
                "POST /api/qa/browser/sessions/s%3F1/viewport",
                Some(json!({ "preset": "iphone" })),
                envelope.clone(),
            ),
            Exchange::json(
                "POST /api/qa/browser/sessions/s%3F1/input",
                Some(json!({ "kind": "wheel", "x": 10.5, "y": 13.0, "deltaY": -80.0, "text": null, "key": null })),
                envelope.clone(),
            ),
            Exchange::png("GET /api/qa/browser/sessions/s%3F1/screenshot"),
            Exchange::json("GET /api/qa/browser/sessions/s%3F1/diagnostics", None, diagnostics.clone()),
            Exchange::json(
                "POST /api/qa/browser/sessions/s%3F1/assert",
                Some(json!({ "textContains": "Welcome", "selectorVisible": "main", "noConsoleErrors": true })),
                assertion.clone(),
            ),
            Exchange::json("DELETE /api/qa/browser/sessions/s%3F1", None, closed.clone()),
        ]).await;

        let sessions = client.list_qa_browser_sessions().await.unwrap();
        assert_eq!(serde_json::to_value(sessions).unwrap(), list);
        let session = client
            .create_qa_browser_session(&QaBrowserCreateRequest {
                url: None,
                preset: Some("iphone".to_string()),
                project_id: Some("project-1".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(session).unwrap(), envelope);
        let session = client
            .navigate_qa_browser(
                "s?1",
                &QaBrowserNavigateRequest {
                    url: "https://example.test".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(session).unwrap(), envelope);
        let session = client
            .set_qa_browser_viewport(
                "s?1",
                &QaBrowserViewportRequest {
                    preset: QaBrowserPreset::Iphone,
                },
            )
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(session).unwrap(), envelope);
        let mut input = QaBrowserInput::new(QaBrowserInputKind::Wheel);
        (input.x, input.y, input.delta_y) = (Some(10.5), Some(13.0), Some(-80.0));
        let session = client.send_qa_browser_input("s?1", &input).await.unwrap();
        assert_eq!(serde_json::to_value(session).unwrap(), envelope);
        assert_eq!(client.get_qa_browser_screenshot("s?1").await.unwrap(), PNG);
        let received = client.get_qa_browser_diagnostics("s?1").await.unwrap();
        assert_eq!(serde_json::to_value(received).unwrap(), diagnostics);
        let received = client
            .assert_qa_browser(
                "s?1",
                &QaBrowserAssertRequest {
                    text_contains: Some("Welcome".to_string()),
                    selector_visible: Some("main".to_string()),
                    no_console_errors: Some(true),
                },
            )
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(received).unwrap(), assertion);
        let received = client.close_qa_browser_session("s?1").await.unwrap();
        assert_eq!(serde_json::to_value(received).unwrap(), closed);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn mobile_routes_match_the_wire_contract() {
        let devices = json!({ "devices": [
            { "platform": "android", "deviceId": "local:123", "name": "Emulator", "state": "ready", "canTouch": true },
            { "platform": "ios", "deviceId": "test-sim", "name": "Simulator", "state": "booted", "canTouch": false },
        ]});
        let (client, server) = client_for(vec![
            Exchange::json("GET /api/qa/mobile/devices", None, devices.clone()),
            Exchange::png("GET /api/qa/mobile/devices/android/local:123/screenshot"),
            Exchange::png("GET /api/qa/mobile/devices/ios/test-sim/screenshot"),
            Exchange::json(
                "POST /api/qa/mobile/devices/android/local:123/input",
                Some(json!({ "kind": "tap", "x": 21.0, "y": 30.5, "text": null })),
                json!({ "ok": true }),
            ),
            Exchange::json(
                "POST /api/qa/mobile/devices/android/local:123/input",
                Some(json!({ "kind": "text", "x": null, "y": null, "text": "테스트" })),
                json!({ "ok": true }),
            ),
            Exchange::json(
                "POST /api/qa/mobile/devices/ios/test-sim/input",
                Some(json!({ "kind": "tap", "x": 100.0, "y": 200.0, "text": null })),
                json!({ "ok": true }),
            ),
            Exchange::json(
                "POST /api/qa/mobile/devices/ios/test-sim/input",
                Some(json!({ "kind": "text", "x": null, "y": null, "text": "hello" })),
                json!({ "ok": true }),
            ),
        ])
        .await;

        let result = client.list_qa_mobile_devices().await.unwrap();
        assert_eq!(serde_json::to_value(result).unwrap(), devices);
        for (platform, id) in [
            (QaPlatform::Android, "local:123"),
            (QaPlatform::Ios, "test-sim"),
        ] {
            assert_eq!(
                client.get_qa_mobile_screenshot(platform, id).await.unwrap(),
                PNG
            );
        }
        for input in [
            QaMobileInput {
                kind: QaMobileInputKind::Tap,
                x: Some(21.0),
                y: Some(30.5),
                text: None,
            },
            QaMobileInput {
                kind: QaMobileInputKind::Text,
                x: None,
                y: None,
                text: Some("테스트".to_string()),
            },
        ] {
            assert!(
                client
                    .send_qa_mobile_input(QaPlatform::Android, "local:123", &input)
                    .await
                    .unwrap()
                    .ok
            );
        }
        for input in [
            QaMobileInput {
                kind: QaMobileInputKind::Tap,
                x: Some(100.0),
                y: Some(200.0),
                text: None,
            },
            QaMobileInput {
                kind: QaMobileInputKind::Text,
                x: None,
                y: None,
                text: Some("hello".to_string()),
            },
        ] {
            assert!(
                client
                    .send_qa_mobile_input(QaPlatform::Ios, "test-sim", &input)
                    .await
                    .unwrap()
                    .ok
            );
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn mobile_boot_route_matches_wire_contract() {
        let android_reply = json!({
            "ok": true,
            "platform": "android",
            "deviceId": "avd:Medium_Phone",
            "booting": true,
        });
        let ios_reply = json!({
            "ok": true,
            "platform": "ios",
            "deviceId": "8010C576-41B5-4C64-BA6C-8D3CE304109B",
            "booting": true,
        });
        let (client, server) = client_for(vec![
            Exchange::json(
                "POST /api/qa/mobile/devices/android/avd:Medium_Phone/boot",
                None,
                android_reply.clone(),
            ),
            Exchange::json(
                "POST /api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/boot",
                None,
                ios_reply.clone(),
            ),
        ])
        .await;

        let android = client
            .boot_mobile_device(QaPlatform::Android, "avd:Medium_Phone")
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(android).unwrap(), android_reply);
        let ios = client
            .boot_mobile_device(QaPlatform::Ios, "8010C576-41B5-4C64-BA6C-8D3CE304109B")
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(ios).unwrap(), ios_reply);
        assert!(matches!(
            client
                .boot_mobile_device(QaPlatform::Android, "../escape")
                .await,
            Err(DeskError::InvalidConfig(_))
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn mobile_shutdown_route_matches_wire_contract() {
        let android_reply = json!({
            "ok": true,
            "platform": "android",
            "deviceId": "emulator-5554",
            "shutdown": true,
        });
        let ios_reply = json!({
            "ok": true,
            "platform": "ios",
            "deviceId": "8010C576-41B5-4C64-BA6C-8D3CE304109B",
            "shutdown": true,
        });
        let (client, server) = client_for(vec![
            Exchange::json(
                "POST /api/qa/mobile/devices/android/emulator-5554/shutdown",
                None,
                android_reply.clone(),
            ),
            Exchange::json(
                "POST /api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/shutdown",
                None,
                ios_reply.clone(),
            ),
        ])
        .await;

        let android = client
            .shutdown_mobile_device(QaPlatform::Android, "emulator-5554")
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(android).unwrap(), android_reply);
        let ios = client
            .shutdown_mobile_device(QaPlatform::Ios, "8010C576-41B5-4C64-BA6C-8D3CE304109B")
            .await
            .unwrap();
        assert_eq!(serde_json::to_value(ios).unwrap(), ios_reply);
        assert!(matches!(
            client
                .shutdown_mobile_device(QaPlatform::Android, "../escape")
                .await,
            Err(DeskError::InvalidConfig(_))
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn screenshot_preserves_http_error_and_gate() {
        let mut error = Exchange::json(
            "GET /api/qa/browser/sessions/expired/screenshot",
            None,
            json!({ "message": "session expired" }),
        );
        error.status = "410 Gone";
        let (client, server) = client_for(vec![error]).await;
        assert!(matches!(
            client.get_qa_browser_screenshot("expired").await,
            Err(DeskError::HttpStatus { status: 410, message }) if message.contains("session expired")
        ));
        assert!(matches!(
            client.get_qa_browser_screenshot("../sessions").await,
            Err(DeskError::InvalidConfig(_))
        ));
        client.gate().revoke();
        assert!(matches!(
            client.get_qa_browser_screenshot("expired").await,
            Err(DeskError::SessionRevoked)
        ));
        server.await.unwrap();
    }

    #[test]
    fn defaults_and_wire_enums() {
        let extension = json!({ "url": null, "preset": "custom", "projectId": null });
        let request: QaBrowserCreateRequest = serde_json::from_value(extension.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), extension);
        let summary: QaBrowserSessionSummary =
            serde_json::from_value(json!({ "sessionId": "session" })).unwrap();
        assert_eq!(
            summary,
            QaBrowserSessionSummary {
                session_id: "session".to_string(),
                ..Default::default()
            }
        );
        let result: QaBrowserAssertResponse =
            serde_json::from_value(json!({ "passed": true })).unwrap();
        assert!(!result.is_af_run_done);
        let device: QaMobileDevice = serde_json::from_value(json!({ "platform": "ios" })).unwrap();
        assert!(!device.can_touch);
        assert_eq!(device.touch_blocked_reason, None);

        let ios_payload = json!({
            "platform": "ios",
            "deviceId": "8010C576-41B5-4C64-BA6C-8D3CE304109B",
            "name": "iPhone 18 Pro",
            "state": "Booted",
            "canTouch": false,
            "touchBlockedReason": "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
        });
        let ios_device: QaMobileDevice = serde_json::from_value(ios_payload.clone()).unwrap();
        assert!(!ios_device.can_touch);
        assert_eq!(
            ios_device.touch_blocked_reason.as_deref(),
            Some(
                "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
            )
        );
        assert_eq!(serde_json::to_value(&ios_device).unwrap(), ios_payload);

        let android_payload = json!({
            "platform": "android",
            "deviceId": "emulator-5554",
            "name": "Pixel 8",
            "state": "device",
            "canTouch": true
        });
        let android_device: QaMobileDevice =
            serde_json::from_value(android_payload.clone()).unwrap();
        assert!(android_device.can_touch);
        assert_eq!(android_device.touch_blocked_reason, None);
        let android_round_trip = serde_json::to_value(&android_device).unwrap();
        assert_eq!(android_round_trip, android_payload);
        assert!(android_round_trip.get("touchBlockedReason").is_none());
        for (preset, wire) in [
            (QaBrowserPreset::Desktop, "desktop"),
            (QaBrowserPreset::Iphone, "iphone"),
            (QaBrowserPreset::Android, "android"),
            (QaBrowserPreset::Tablet, "tablet"),
        ] {
            assert_eq!(serde_json::to_value(preset).unwrap(), json!(wire));
            assert_eq!(preset.as_str(), wire);
        }
        for (kind, wire) in [
            (QaBrowserInputKind::Click, "click"),
            (QaBrowserInputKind::Wheel, "wheel"),
            (QaBrowserInputKind::Text, "text"),
            (QaBrowserInputKind::Key, "key"),
            (QaBrowserInputKind::Back, "back"),
            (QaBrowserInputKind::Reload, "reload"),
        ] {
            let input: QaBrowserInput = serde_json::from_value(json!({ "kind": wire })).unwrap();
            assert_eq!(input, QaBrowserInput::new(kind));
        }
    }
}
