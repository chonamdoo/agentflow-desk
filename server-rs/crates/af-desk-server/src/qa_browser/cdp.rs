use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use super::diagnostics::{Diagnostics, field, redact, redact_url};
pub use super::policy::{PNG_MAGIC, Viewport, browser_url, decode_base64};
use super::{QaError, QaResult};

const CDP_TIMEOUT: Duration = Duration::from_secs(10);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(super) struct Cdp {
    commands: mpsc::Sender<Command>,
    diagnostics: Arc<Mutex<Diagnostics>>,
    metadata: Arc<Mutex<PageMetadata>>,
    page: watch::Receiver<PageProgress>,
    target: String,
    task: JoinHandle<()>,
}

struct Command {
    method: &'static str,
    params: Value,
    session: Option<String>,
    reply: oneshot::Sender<QaResult<Value>>,
}

#[derive(Default)]
struct PageProgress {
    target_id: String,
    frame_id: String,
    ready_loader: String,
    revision: u64,
}

#[derive(Clone)]
pub(super) struct PageMetadata {
    pub url: String,
    pub title: String,
}

impl PageMetadata {
    pub fn read(value: &Value) -> QaResult<Self> {
        let url = required_string(value, "url")?;
        if url != "about:blank" {
            browser_url(url)?;
        }
        let title = required_string(value, "title")?;
        Ok(Self {
            url: redact_url(url),
            title: redact(title),
        })
    }
}

impl Cdp {
    pub async fn connect(port: u16, path: &str) -> QaResult<Self> {
        if port == 0 || !valid_browser_path(path) {
            return Err(QaError::browser("Invalid browser debugging endpoint"));
        }
        let endpoint = format!("ws://{}:{port}{path}", Ipv4Addr::LOCALHOST);
        let (socket, _) = tokio::time::timeout(CDP_TIMEOUT, connect_async(endpoint))
            .await
            .map_err(|_| QaError::timeout("Browser debugging connection timed out"))?
            .map_err(|_| QaError::browser("Could not connect to browser debugging endpoint"))?;
        let (commands, receiver) = mpsc::channel(1);
        let (page_tx, page) = watch::channel(PageProgress::default());
        let diagnostics = Arc::new(Mutex::new(Diagnostics::default()));
        let metadata = Arc::new(Mutex::new(PageMetadata {
            url: "about:blank".into(),
            title: String::new(),
        }));
        let task = tokio::spawn(
            Connection {
                socket,
                diagnostics: Arc::clone(&diagnostics),
                metadata: Arc::clone(&metadata),
                page: page_tx.clone(),
                sequence: 0,
            }
            .run(receiver),
        );
        let mut cdp = Self {
            commands,
            diagnostics,
            metadata,
            page,
            target: String::new(),
            task,
        };
        cdp.attach_page(&page_tx).await?;
        Ok(cdp)
    }

    async fn attach_page(&mut self, page: &watch::Sender<PageProgress>) -> QaResult<()> {
        let targets = self.send("Target.getTargets", json!({}), None).await?;
        let target = targets["targetInfos"]
            .as_array()
            .and_then(|items| items.iter().find(|item| field(item, "type") == "page"))
            .and_then(|target| target["targetId"].as_str())
            .ok_or_else(|| QaError::browser("Browser did not expose a page target"))?;
        page.send_modify(|page| page.target_id = target.to_owned());
        let attachment = self
            .send(
                "Target.attachToTarget",
                json!({
                    "targetId": target, "flatten": true,
                }),
                None,
            )
            .await?;
        self.target = required_string(&attachment, "sessionId")?.to_owned();
        for method in ["Page.enable", "Runtime.enable", "Network.enable"] {
            self.command(method, json!({})).await?;
        }
        self.command("Page.setLifecycleEventsEnabled", json!({"enabled": true}))
            .await?;
        self.send("Target.setDiscoverTargets", json!({"discover": true}), None)
            .await?;
        Ok(())
    }

    async fn send(
        &self,
        method: &'static str,
        params: Value,
        session: Option<String>,
    ) -> QaResult<Value> {
        tokio::time::timeout(CDP_TIMEOUT, async {
            let (reply, response) = oneshot::channel();
            self.commands
                .send(Command {
                    method,
                    params,
                    session,
                    reply,
                })
                .await
                .map_err(|_| disconnected())?;
            response.await.map_err(|_| disconnected())?
        })
        .await
        .map_err(|_| QaError::timeout("Browser command timed out"))?
    }

    pub async fn command(&self, method: &'static str, params: Value) -> QaResult<Value> {
        self.send(method, params, Some(self.target.clone())).await
    }

    pub async fn close(&self) -> QaResult<()> {
        self.send("Browser.close", json!({}), None).await?;
        Ok(())
    }

    pub async fn diagnostics(&self) -> tokio::sync::MutexGuard<'_, Diagnostics> {
        self.diagnostics.lock().await
    }

    pub async fn page_metadata(&self) -> PageMetadata {
        self.metadata.lock().await.clone()
    }

    pub async fn refresh_metadata(&self) -> QaResult<()> {
        let value = self
            .evaluate("({url: location.href, title: document.title})")
            .await?;
        *self.metadata.lock().await = PageMetadata::read(&value)?;
        Ok(())
    }

    pub async fn user_agent(&self) -> QaResult<String> {
        let result = self.send("Browser.getVersion", json!({}), None).await?;
        Ok(required_string(&result, "userAgent")?.to_owned())
    }

    pub async fn viewport(&self, viewport: Viewport, default_agent: &str) -> QaResult<()> {
        self.command(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": viewport.width, "height": viewport.height,
                "deviceScaleFactor": viewport.dpr, "mobile": viewport.mobile,
                "screenWidth": viewport.width, "screenHeight": viewport.height,
            }),
        )
        .await?;
        self.command(
            "Emulation.setTouchEmulationEnabled",
            json!({
                "enabled": viewport.mobile, "maxTouchPoints": if viewport.mobile { 5 } else { 1 },
            }),
        )
        .await?;
        self.command(
            "Emulation.setUserAgentOverride",
            json!({
                "userAgent": viewport.user_agent.unwrap_or(default_agent),
            }),
        )
        .await?;
        Ok(())
    }

    pub async fn navigate(&self, url: &url::Url) -> QaResult<()> {
        let result = self
            .command("Page.navigate", json!({"url": url.as_str()}))
            .await?;
        if let Some(error) = result["errorText"].as_str() {
            return Err(QaError::navigation(error));
        }
        if result["isDownload"].as_bool() == Some(true) {
            return Err(QaError::browser("Navigation resulted in a download"));
        }
        if let Some(loader) = result["loaderId"].as_str() {
            self.wait_for_page(|page| page.ready_loader == loader)
                .await?;
        }
        Ok(())
    }

    pub async fn reload(&self) -> QaResult<()> {
        let revision = self.page.borrow().revision;
        self.command("Page.reload", json!({})).await?;
        self.wait_for_page(|page| page.revision != revision).await
    }

    pub async fn back(&self) -> QaResult<()> {
        let history = self.command("Page.getNavigationHistory", json!({})).await?;
        let index = history["currentIndex"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| QaError::browser("Browser returned invalid navigation history"))?;
        let Some(previous) = index.checked_sub(1) else {
            return Ok(());
        };
        let entry = &history["entries"][previous];
        let url = required_string(entry, "url")?;
        if url != "about:blank" {
            browser_url(url)?;
        }
        let entry_id = entry["id"]
            .as_i64()
            .ok_or_else(|| QaError::browser("Browser returned an invalid history entry"))?;
        let revision = self.page.borrow().revision;
        self.command("Page.navigateToHistoryEntry", json!({"entryId": entry_id}))
            .await?;
        self.wait_for_page(|page| page.revision != revision).await
    }

    async fn wait_for_page(&self, ready: impl Fn(&PageProgress) -> bool) -> QaResult<()> {
        tokio::time::timeout(CDP_TIMEOUT, self.page.clone().wait_for(ready))
            .await
            .map_err(|_| QaError::timeout("Page navigation timed out"))?
            .map_err(|_| disconnected())?;
        Ok(())
    }

    pub async fn screenshot(&self) -> QaResult<Vec<u8>> {
        let result = self
            .command("Page.captureScreenshot", json!({"format": "png"}))
            .await?;
        decode_base64(required_string(&result, "data")?)
            .filter(|bytes| bytes.starts_with(PNG_MAGIC))
            .ok_or_else(|| QaError::browser("Browser returned an invalid PNG"))
    }

    pub async fn evaluate(&self, expression: &str) -> QaResult<Value> {
        let tree = self.command("Page.getFrameTree", json!({})).await?;
        let frame = required_string(&tree["frameTree"]["frame"], "id")?;
        let world = self
            .command(
                "Page.createIsolatedWorld",
                json!({
                    "frameId": frame, "worldName": "qa-inspection",
                }),
            )
            .await?;
        let context = world["executionContextId"]
            .as_i64()
            .ok_or_else(|| QaError::browser("Browser did not expose an inspection context"))?;
        let result = self.command("Runtime.evaluate", json!({
            "expression": expression, "contextId": context, "returnByValue": true, "silent": true, "awaitPromise": true,
        })).await?;
        if result.get("exceptionDetails").is_some() {
            return Err(QaError::browser("Browser page inspection failed"));
        }
        result["result"]
            .get("value")
            .cloned()
            .ok_or_else(|| QaError::browser("Browser returned no inspection result"))
    }
}

impl Drop for Cdp {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Connection {
    socket: Socket,
    diagnostics: Arc<Mutex<Diagnostics>>,
    metadata: Arc<Mutex<PageMetadata>>,
    page: watch::Sender<PageProgress>,
    sequence: u64,
}

impl Connection {
    async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        loop {
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { return };
                    let result = tokio::time::timeout(CDP_TIMEOUT, self.exchange(&command)).await;
                    match result {
                        Ok(Ok(payload)) => {
                            let _ = command.reply.send(command_result(payload, command.method));
                        }
                        Ok(Err(err)) => {
                            let _ = command.reply.send(Err(err));
                            return;
                        }
                        Err(_) => {
                            let _ = command.reply.send(Err(QaError::timeout("Browser command timed out")));
                            return;
                        }
                    }
                }
                event = self.socket.next() => {
                    let Ok(value) = message_value(event) else { return };
                    self.event(&value).await;
                }
            }
        }
    }

    async fn exchange(&mut self, command: &Command) -> QaResult<Value> {
        self.sequence += 1;
        let mut request =
            json!({"id": self.sequence, "method": command.method, "params": command.params});
        if let Some(target) = &command.session {
            request["sessionId"] = json!(target);
        }
        self.socket
            .send(Message::Text(request.to_string().into()))
            .await
            .map_err(|_| disconnected())?;
        loop {
            let value = message_value(self.socket.next().await)?;
            if value["id"].as_u64() == Some(self.sequence) {
                return Ok(value);
            }
            self.event(&value).await;
        }
    }

    async fn event(&self, value: &Value) {
        if value.get("method").is_none() {
            return;
        }
        let params = &value["params"];
        match value["method"].as_str() {
            Some("Target.targetInfoChanged") => self.update_metadata(&params["targetInfo"]).await,
            Some("Page.frameNavigated") if params["frame"].get("parentId").is_none() => {
                self.page.send_modify(|page| {
                    page.frame_id = field(&params["frame"], "id").to_owned();
                    if field(params, "type") == "BackForwardCacheRestore" {
                        page.revision += 1;
                    }
                });
            }
            Some("Page.lifecycleEvent") if field(params, "name") == "DOMContentLoaded" => {
                self.page.send_if_modified(|page| {
                    if page.frame_id != field(params, "frameId") {
                        return false;
                    }
                    page.ready_loader = field(params, "loaderId").to_owned();
                    page.revision += 1;
                    true
                });
            }
            Some("Page.navigatedWithinDocument") => {
                self.page.send_if_modified(|page| {
                    if page.frame_id != field(params, "frameId") {
                        return false;
                    }
                    page.revision += 1;
                    true
                });
            }
            _ => self.diagnostics.lock().await.event(value),
        }
    }

    async fn update_metadata(&self, target: &Value) {
        if self.page.borrow().target_id != field(target, "targetId") {
            return;
        }
        if let Ok(metadata) = PageMetadata::read(target) {
            *self.metadata.lock().await = metadata;
        }
    }
}

fn message_value(
    message: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
) -> QaResult<Value> {
    match message {
        Some(Ok(Message::Text(text))) => serde_json::from_str(text.as_str())
            .map_err(|_| QaError::browser("Browser sent invalid debugging data")),
        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => Err(disconnected()),
        _ => Ok(Value::Null),
    }
}

fn command_result(payload: Value, method: &str) -> QaResult<Value> {
    payload
        .get("result")
        .cloned()
        .ok_or_else(|| QaError::command(method))
}

pub(super) fn required_string<'a>(result: &'a Value, key: &str) -> QaResult<&'a str> {
    result[key]
        .as_str()
        .ok_or_else(|| QaError::browser("Invalid browser debugging response"))
}

fn valid_browser_path(path: &str) -> bool {
    path.strip_prefix("/devtools/browser/").is_some_and(|id| {
        !id.is_empty()
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

fn disconnected() -> QaError {
    QaError::browser("Browser debugging connection closed")
}
