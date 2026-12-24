use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;
use url::Url;
use uuid::Uuid;

use super::cdp::Cdp;
use super::diagnostics::Diagnostics;
pub use super::policy::Viewport;
use super::process::BrowserProcess;
use super::{QaError, QaResult};

pub(super) struct Session {
    pub last_activity: Instant,
    id: Uuid,
    process: BrowserProcess,
    cdp: Cdp,
    default_agent: String,
    viewport: Viewport,
    frame_seq: u64,
    redactor: af_journey_runner::ui_core::SurfaceRedactor,
}

impl Session {
    pub async fn initialize(
        id: Uuid,
        mut process: BrowserProcess,
        viewport: Viewport,
        url: Option<Url>,
        mut shutdown: watch::Receiver<bool>,
    ) -> QaResult<Self> {
        let connection = tokio::select! {
            result = process.connect() => result,
            _ = shutdown.wait_for(|stopping| *stopping) => Err(QaError::shutting_down()),
        };
        let cdp = match connection {
            Ok(cdp) => cdp,
            Err(err) => {
                process.close(None).await?;
                return Err(err);
            }
        };
        let state = tokio::select! {
            result = initial_page(&cdp, viewport, url.as_ref()) => result,
            _ = shutdown.wait_for(|stopping| *stopping) => Err(QaError::shutting_down()),
        };
        let default_agent = match state {
            Ok(state) => state,
            Err(err) => {
                process.close(Some(&cdp)).await?;
                return Err(err);
            }
        };
        Ok(Self {
            last_activity: Instant::now(),
            id,
            process,
            cdp,
            default_agent,
            viewport,
            frame_seq: 0,
            redactor: Default::default(),
        })
    }

    pub async fn close(self) -> QaResult<()> {
        self.process.close(Some(&self.cdp)).await
    }

    pub async fn summary(&self) -> Value {
        self.summary_with(&*self.cdp.diagnostics().await).await
    }

    async fn summary_with(&self, diagnostics: &Diagnostics) -> Value {
        let page = self.cdp.page_metadata().await;
        json!({
            "sessionId": self.id.to_string(), "url": page.url, "title": page.title,
            "preset": self.viewport.name, "width": self.viewport.width,
            "height": self.viewport.height, "isMobile": self.viewport.mobile,
            "consoleErrorCount": diagnostics.console_error_count,
            "networkErrorCount": diagnostics.network_error_count, "frameSeq": self.frame_seq,
        })
    }

    pub async fn diagnostics(&self) -> Value {
        let diagnostics = self.cdp.diagnostics().await;
        diagnostics.snapshot(self.summary_with(&diagnostics).await)
    }

    pub async fn navigate(&mut self, url: &Url) -> QaResult<()> {
        self.cdp.navigate(url).await?;
        self.cdp.refresh_metadata().await
    }

    pub async fn viewport(&mut self, viewport: Viewport) -> QaResult<()> {
        self.cdp.viewport(viewport, &self.default_agent).await?;
        self.viewport = viewport;
        Ok(())
    }

    pub async fn input(&mut self, input: Input<'_>) -> QaResult<()> {
        let navigated = matches!(input, Input::Back | Input::Reload);
        input.dispatch(&self.cdp).await?;
        if navigated {
            self.cdp.refresh_metadata().await?;
        }
        Ok(())
    }

    pub async fn surface(&mut self) -> QaResult<Value> {
        let snapshot = Uuid::new_v4().to_string();
        let js = include_str!("surface.js");
        self.cdp
            .command("Network.setBypassServiceWorker", json!({"bypass":true}))
            .await?;
        let observed = self
            .cdp
            .evaluate(&format!("{js}({})", json!(snapshot)))
            .await;
        self.cdp
            .command("Network.setBypassServiceWorker", json!({"bypass":false}))
            .await?;
        #[derive(serde::Deserialize)]
        struct Dom {
            nodes: Vec<af_journey_runner::ui_core::SemanticNode>,
            secrets: Vec<String>,
        }
        let observed = observed?;
        if observed["pageStatus"].is_number() {
            return Err(QaError::new(
                hyper::StatusCode::UNPROCESSABLE_ENTITY,
                "qa_page_status",
                "Live page returned an error",
            ));
        }
        if observed["overBudget"] == true {
            return Err(QaError::invalid("surface node limit"));
        }
        let mut dom: Dom =
            serde_json::from_value(observed).map_err(|_| QaError::browser("Invalid live DOM"))?;
        self.redactor
            .observe(&mut dom.nodes, dom.secrets)
            .map_err(QaError::browser)?;
        Ok(json!({"snapshot":snapshot,"nodes":dom.nodes}))
    }

    pub async fn surface_action(&mut self, body: &Value) -> QaResult<Value> {
        let snapshot = body["snapshot"]
            .as_str()
            .ok_or_else(|| QaError::invalid("Missing snapshot"))?;
        let index = body["index"]
            .as_u64()
            .ok_or_else(|| QaError::invalid("Missing index"))?;
        let action: af_journey_runner::ui_core::Action =
            serde_json::from_value(body["action"].clone())
                .map_err(|_| QaError::invalid("Invalid surface action"))?;
        if !self.redactor.permits(&action) {
            return Ok(json!({"applied":false}));
        }
        let js = include_str!("surface_action.js");
        let key = match &action {
            af_journey_runner::ui_core::Action::Press { key } => {
                Some(Key::parse(if key == "Space" { " " } else { key })?)
            }
            _ => None,
        };
        let applied = self
            .cdp
            .evaluate(&format!(
                "{js}({},{index},{})",
                json!(snapshot),
                json!(action)
            ))
            .await?;
        if applied != true {
            return Ok(json!({"applied":false}));
        }
        if let Some(key) = key {
            key.dispatch(&self.cdp).await?;
        }
        Ok(json!({"applied":true}))
    }

    pub async fn screenshot(&mut self) -> QaResult<Vec<u8>> {
        let png = self.cdp.screenshot().await?;
        self.frame_seq = self.frame_seq.saturating_add(1);
        Ok(png)
    }

    pub async fn assert(&self, assertions: Assertions<'_>) -> QaResult<Value> {
        let mut checks = Vec::new();
        if assertions.text_contains.is_some() || assertions.selector_visible.is_some() {
            let results = self.cdp.evaluate(&assertions.expression()).await?;
            if assertions.text_contains.is_some() {
                checks.push(check(
                    "textContains",
                    results["textContains"].as_bool() == Some(true),
                ));
            }
            if assertions.selector_visible.is_some() {
                checks.push(check(
                    "selectorVisible",
                    results["selectorVisible"].as_bool() == Some(true),
                ));
            }
        }
        if assertions.no_console_errors == Some(true) {
            let no_errors = self.cdp.diagnostics().await.console_error_count == 0;
            checks.push(check("noConsoleErrors", no_errors));
        }
        let passed = checks.iter().all(|check| check["passed"] == true);
        Ok(json!({"passed": passed, "isAfRunDone": false, "checks": checks}))
    }
}

async fn initial_page(cdp: &Cdp, viewport: Viewport, url: Option<&Url>) -> QaResult<String> {
    let default_agent = cdp.user_agent().await?;
    cdp.viewport(viewport, &default_agent).await?;
    if let Some(url) = url {
        cdp.navigate(url).await?;
    }
    cdp.refresh_metadata().await?;
    Ok(default_agent)
}

fn check(name: &str, passed: bool) -> Value {
    json!({"name": name, "passed": passed, "detail": if passed { "passed" } else { "failed" }})
}

pub(super) struct Assertions<'a> {
    pub text_contains: Option<&'a str>,
    pub selector_visible: Option<&'a str>,
    pub no_console_errors: Option<bool>,
}

impl Assertions<'_> {
    fn expression(&self) -> String {
        let text = json!(self.text_contains);
        let selector = json!(self.selector_visible);
        format!(
            r#"(() => {{
            const text = {text};
            const selector = {selector};
            let textContains = false;
            let selectorVisible = false;
            if (text !== null) {{
                let visibleText = document.body?.innerText ?? "";
                for (const input of document.querySelectorAll('input[type="password"]')) {{
                    if (input.value) visibleText = visibleText.split(input.value).join("");
                }}
                textContains = visibleText.includes(text);
            }}
            if (selector !== null) {{
                try {{
                    const matches = document.querySelectorAll(selector);
                    selectorVisible = Array.from(matches).some(element => {{
                        const rect = element.getBoundingClientRect();
                        return rect.width > 0 && rect.height > 0 &&
                            element.checkVisibility({{checkOpacity: true, checkVisibilityCSS: true}});
                    }});
                }} catch {{}}
            }}
            return {{textContains, selectorVisible}};
        }})()"#
        )
    }
}

pub(super) enum Input<'a> {
    Click { x: f64, y: f64 },
    Wheel { x: f64, y: f64, delta_y: f64 },
    Text(&'a str),
    Key(Key<'a>),
    Back,
    Reload,
}

impl Input<'_> {
    async fn dispatch(self, cdp: &Cdp) -> QaResult<()> {
        match self {
            Self::Click { x, y } => {
                for event in ["mousePressed", "mouseReleased"] {
                    cdp.command(
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": event, "x": x, "y": y, "button": "left", "clickCount": 1,
                        }),
                    )
                    .await?;
                }
            }
            Self::Wheel { x, y, delta_y } => {
                cdp.command(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mouseWheel", "x": x, "y": y, "deltaX": 0, "deltaY": delta_y,
                    }),
                )
                .await?;
            }
            Self::Text(text) => {
                cdp.command("Input.insertText", json!({"text": text}))
                    .await?;
            }
            Self::Key(key) => key.dispatch(cdp).await?,
            Self::Back => cdp.back().await?,
            Self::Reload => cdp.reload().await?,
        }
        Ok(())
    }
}

pub(super) struct Key<'a> {
    key: &'a str,
    code: &'a str,
    virtual_code: u32,
    text: Option<&'a str>,
}

impl<'a> Key<'a> {
    pub fn parse(key: &'a str) -> QaResult<Self> {
        let virtual_code = match key {
            "Backspace" => 8,
            "Tab" => 9,
            "Enter" => 13,
            "Escape" => 27,
            " " => 32,
            "PageUp" => 33,
            "PageDown" => 34,
            "End" => 35,
            "Home" => 36,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            "Delete" => 46,
            _ if key.chars().count() == 1 && !key.chars().any(char::is_control) => {
                return Ok(Self {
                    key,
                    code: "",
                    virtual_code: 0,
                    text: Some(key),
                });
            }
            _ => return Err(QaError::invalid("Unsupported browser key")),
        };
        let (code, text) = match key {
            " " => ("Space", Some(" ")),
            "Enter" => ("Enter", Some("\r")),
            _ => (key, None),
        };
        Ok(Self {
            key,
            code,
            virtual_code,
            text,
        })
    }

    async fn dispatch(self, cdp: &Cdp) -> QaResult<()> {
        let base = json!({
            "key": self.key, "code": self.code, "windowsVirtualKeyCode": self.virtual_code,
        });
        let mut down = base.clone();
        down["type"] = json!(if self.text.is_some() {
            "keyDown"
        } else {
            "rawKeyDown"
        });
        if let Some(text) = self.text {
            down["text"] = json!(text);
        }
        cdp.command("Input.dispatchKeyEvent", down).await?;
        let mut up = base;
        up["type"] = json!("keyUp");
        cdp.command("Input.dispatchKeyEvent", up).await?;
        Ok(())
    }
}
