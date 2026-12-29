use std::sync::Arc;

use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use super::mobile::{
    self, AndroidAvdBootOutcome, AndroidBootMode, ElementAction, IOS_BASELINE_BLOCKED_REASON,
    IOS_ELEMENT_ACTION_BLOCKED_REASON, IOS_FRAMESTATS_BLOCKED_REASON, IOS_HIERARCHY_BLOCKED_REASON,
    Platform, ScrollDirection, UiSelector,
};
pub use super::policy::{Viewport, browser_url};
use super::session::{Assertions, Input, Key, Session};
use super::{AllowedProjects, QaBrowserManager, QaError, QaResult, SessionHandle};
use af_desk_core::capability_status::{Capability, Reason};

pub async fn handle(
    method: &Method,
    path: &str,
    raw_query: Option<&str>,
    manager: &Arc<QaBrowserManager>,
    allowed: AllowedProjects<'_>,
    body: &[u8],
) -> Option<QaResult<Reply>> {
    let segments = path
        .strip_prefix("/api/qa/")?
        .split('/')
        .collect::<Vec<_>>();
    let response = match (method, segments.as_slice()) {
        (&Method::GET, ["browser", "sessions"]) => Ok(Reply::ok(manager.list(allowed).await)),
        (&Method::POST, ["browser", "sessions"]) => create(manager, allowed, body).await,
        (&Method::DELETE, ["browser", "sessions", id]) => close(manager, allowed, id).await,
        (
            &Method::POST,
            [
                "browser",
                "sessions",
                id,
                action @ ("navigate" | "viewport" | "input" | "assert" | "surface"),
            ],
        )
        | (
            &Method::GET,
            [
                "browser",
                "sessions",
                id,
                action @ ("screenshot" | "diagnostics" | "surface"),
            ],
        ) => match parse_session_id(id) {
            Ok(id) => match manager.get(id, allowed).await {
                Ok(handle) => session_action(&handle, method, action, body).await,
                Err(err) => Err(err),
            },
            Err(err) => Err(err),
        },
        (&Method::GET, ["mobile", "devices"]) => Ok(Reply::ok(mobile::devices().await)),
        (&Method::GET, ["mobile", "devices", platform, id, "screenshot"]) => {
            mobile_screenshot(platform, id).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "input"]) => {
            mobile_input(platform, id, body).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "boot"]) => {
            mobile_boot(platform, id, allowed, body).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "shutdown"]) => {
            mobile_shutdown(platform, id, allowed).await
        }
        (&Method::GET, ["mobile", "devices", platform, id, "hierarchy"]) => {
            mobile_hierarchy(platform, id).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "element-action"]) => {
            mobile_element_action(platform, id, body).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "baseline"]) => {
            mobile_baseline(platform, id, manager).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "compare"]) => {
            mobile_compare(platform, id, manager).await
        }
        (&Method::GET, ["mobile", "devices", platform, id, "framestats"]) => {
            mobile_framestats_from_query(platform, id, raw_query.unwrap_or_default()).await
        }
        (&Method::GET, ["mobile", "devices", platform, id, "framestats", package]) => {
            mobile_framestats(platform, id, package).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "framestats"]) => {
            mobile_framestats_from_body(platform, id, body).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "launch"]) => {
            mobile_launch(platform, id, body).await
        }
        _ => return None,
    };
    Some(response)
}

pub async fn create(
    manager: &Arc<QaBrowserManager>,
    allowed: AllowedProjects<'_>,
    body: &[u8],
) -> QaResult<Reply> {
    let body = JsonBody::parse(body)?;
    let url = body.string("url")?.map(browser_url).transpose()?;
    let viewport = Viewport::parse(body.string("preset")?.unwrap_or("desktop"))?;
    let project_id = body.string("projectId")?.unwrap_or_default().trim();
    if allowed.is_some_and(|ids| !ids.iter().any(|id| id == project_id)) {
        return Err(QaError::project_not_found(project_id));
    }
    let session = manager
        .create(viewport, url, project_id.to_string())
        .await?;
    Ok(Reply::Json(
        StatusCode::CREATED,
        json!({"session": session}),
    ))
}

async fn close(
    manager: &Arc<QaBrowserManager>,
    allowed: AllowedProjects<'_>,
    id: &str,
) -> QaResult<Reply> {
    let id = parse_session_id(id)?;
    manager.close(id, allowed).await?;
    Ok(Reply::ok(
        json!({"closed": true, "sessionId": id.to_string()}),
    ))
}

async fn session_action(
    handle: &SessionHandle,
    method: &Method,
    action: &str,
    body: &[u8],
) -> QaResult<Reply> {
    let mut guard = handle.lock().await;
    let session = guard.as_mut().ok_or_else(QaError::not_found)?;
    session.last_activity = Instant::now();
    let result = match action {
        "surface" if method == Method::GET => session.surface().await.map(Reply::ok),
        "surface" => session
            .surface_action(&JsonBody::parse(body)?.0)
            .await
            .map(Reply::ok),
        "screenshot" => session.screenshot().await.map(Reply::Png),
        "diagnostics" => Ok(Reply::ok(session.diagnostics().await)),
        _ => session_mutation(session, action, body).await,
    };
    session.last_activity = Instant::now();
    result
}

async fn session_mutation(session: &mut Session, action: &str, body: &[u8]) -> QaResult<Reply> {
    let body = JsonBody::parse(body)?;
    match action {
        "navigate" => {
            session
                .navigate(&browser_url(body.required_string("url")?)?)
                .await?
        }
        "viewport" => {
            session
                .viewport(Viewport::parse(body.required_string("preset")?)?)
                .await?
        }
        "input" => session.input(body.browser_input()?).await?,
        "assert" => return session.assert(body.assertions()?).await.map(Reply::ok),
        _ => return Err(QaError::not_found()),
    }
    Ok(Reply::ok(json!({"session": session.summary().await})))
}

async fn mobile_screenshot(platform: &str, id: &str) -> QaResult<Reply> {
    mobile::screenshot(Platform::parse(platform)?, id)
        .await
        .map(Reply::Png)
}

async fn mobile_input(platform: &str, id: &str, body: &[u8]) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    if platform == Platform::Ios {
        mobile::ensure_ios_input_available()?;
    }
    mobile::check_id(platform, id)?;
    let body = JsonBody::parse(body)?;
    match body.required_string("kind")? {
        "tap" => {
            mobile::tap(
                platform,
                id,
                body.required_number("x")?,
                body.required_number("y")?,
            )
            .await?
        }
        "text" => mobile::text(platform, id, body.required_string("text")?).await?,
        _ => return Err(QaError::invalid("Unknown mobile input kind")),
    }
    Ok(Reply::ok(json!({"ok": true, "isAfRunDone": false})))
}

fn boot_response_payload(
    platform: Platform,
    id: &str,
    windowless: bool,
    outcome: AndroidAvdBootOutcome,
) -> Value {
    let mut payload = json!({
        "ok": true,
        "platform": platform.name(),
        "deviceId": id,
        "booting": !matches!(outcome, AndroidAvdBootOutcome::AlreadyRunning { .. }),
        "isAfRunDone": false,
    });
    if let Some(obj) = payload.as_object_mut() {
        match outcome {
            AndroidAvdBootOutcome::Launched => {
                if windowless {
                    obj.insert("windowless".to_string(), Value::Bool(true));
                }
            }
            AndroidAvdBootOutcome::AlreadyRunning { serial } => {
                obj.insert("alreadyRunning".to_string(), Value::Bool(true));
                if !serial.is_empty() {
                    obj.insert("serial".to_string(), Value::String(serial));
                }
            }
            AndroidAvdBootOutcome::AlreadyBooting { serial } => {
                obj.insert("alreadyRunning".to_string(), Value::Bool(false));
                obj.insert("alreadyBooting".to_string(), Value::Bool(true));
                if !serial.is_empty() {
                    obj.insert("serial".to_string(), Value::String(serial));
                }
            }
            AndroidAvdBootOutcome::Cancelled => {
                obj.insert("booting".to_string(), Value::Bool(false));
            }
        }
    }
    payload
}

fn ensure_unscoped_mobile_device_lifecycle(allowed: AllowedProjects<'_>) -> QaResult<()> {
    if allowed.is_some() {
        return Err(QaError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Project-scoped mobile sessions cannot boot or shut down shared host devices.",
        ));
    }
    Ok(())
}

async fn mobile_boot(
    platform: &str,
    id: &str,
    allowed: AllowedProjects<'_>,
    body: &[u8],
) -> QaResult<Reply> {
    ensure_unscoped_mobile_device_lifecycle(allowed)?;
    let platform = Platform::parse(platform)?;
    let windowless = if body.iter().all(u8::is_ascii_whitespace) {
        false
    } else {
        JsonBody::parse(body)?
            .optional("windowless", Value::as_bool)?
            .unwrap_or(false)
    };
    let mode = if windowless {
        AndroidBootMode::MirrorWindowless
    } else {
        AndroidBootMode::Normal
    };
    let outcome = mobile::boot_with_mode(platform, id, mode).await?;
    Ok(Reply::ok(boot_response_payload(
        platform, id, windowless, outcome,
    )))
}

async fn mobile_shutdown(
    platform: &str,
    id: &str,
    allowed: AllowedProjects<'_>,
) -> QaResult<Reply> {
    ensure_unscoped_mobile_device_lifecycle(allowed)?;
    let platform = Platform::parse(platform)?;
    mobile::shutdown(platform, id).await?;
    Ok(Reply::ok(json!({
        "ok": true,
        "platform": platform.name(),
        "deviceId": id,
        "shutdown": true,
        "isAfRunDone": false,
    })))
}

async fn mobile_hierarchy(platform: &str, id: &str) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    if platform == Platform::Ios {
        return Err(ios_advanced_unavailable(IOS_HIERARCHY_BLOCKED_REASON));
    }
    mobile::android_hierarchy(id).await.map(Reply::ok)
}

async fn mobile_element_action(platform: &str, id: &str, body: &[u8]) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    if platform == Platform::Ios {
        return Err(ios_advanced_unavailable(IOS_ELEMENT_ACTION_BLOCKED_REASON));
    }
    let body = JsonBody::parse(body)?;
    let action = body.mobile_element_action()?;
    mobile::android_element_action(id, action)
        .await
        .map(Reply::ok)
}

async fn mobile_baseline(platform: &str, id: &str, manager: &QaBrowserManager) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    if platform == Platform::Ios {
        return Err(ios_advanced_unavailable(IOS_BASELINE_BLOCKED_REASON));
    }
    mobile::android_capture_baseline(id, manager.mobile_baselines())
        .await
        .map(Reply::ok)
}

async fn mobile_compare(platform: &str, id: &str, manager: &QaBrowserManager) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    if platform == Platform::Ios {
        return Err(ios_advanced_unavailable(IOS_BASELINE_BLOCKED_REASON));
    }
    mobile::android_compare_baseline(id, manager.mobile_baselines())
        .await
        .map(Reply::ok)
}

async fn mobile_framestats_from_query(
    platform: &str,
    id: &str,
    raw_query: &str,
) -> QaResult<Reply> {
    let package = query_param(raw_query, "package")
        .ok_or_else(|| QaError::invalid("Missing package query parameter"))?;
    mobile_framestats(platform, id, &package).await
}

async fn mobile_framestats_from_body(platform: &str, id: &str, body: &[u8]) -> QaResult<Reply> {
    let body = JsonBody::parse(body)?;
    let package = body.required_string("package")?;
    mobile_framestats(platform, id, package).await
}

async fn mobile_framestats(platform: &str, id: &str, package: &str) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    if platform == Platform::Ios {
        return Err(ios_advanced_unavailable(IOS_FRAMESTATS_BLOCKED_REASON));
    }
    mobile::android_framestats(id, package).await.map(Reply::ok)
}

async fn mobile_launch(platform: &str, id: &str, body: &[u8]) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    let body = JsonBody::parse(body)?;
    match platform {
        Platform::Ios => {
            let bundle_id = body.required_string("bundleId")?;
            mobile::ios_launch(id, bundle_id).await.map(Reply::ok)
        }
        Platform::Android => {
            let package = body.required_string("package")?.to_string();
            let activity = body.string("activity")?.map(str::to_string);
            mobile::android_element_action(id, ElementAction::LaunchApp { package, activity })
                .await
                .map(Reply::ok)
        }
    }
}

fn ios_advanced_unavailable(reason: &str) -> QaError {
    QaError::unavailable(
        Capability::QaIosSimulatorAdvanced,
        Reason::UnsupportedPlatform,
        reason,
    )
}

fn query_param(raw_query: &str, target: &str) -> Option<String> {
    for pair in raw_query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if key == target && !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

fn parse_session_id(id: &str) -> QaResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| QaError::not_found())
}

pub enum Reply {
    Json(StatusCode, Value),
    Png(Vec<u8>),
}

impl Reply {
    fn ok(payload: Value) -> Self {
        Self::Json(StatusCode::OK, payload)
    }
}

struct JsonBody(Value);

impl JsonBody {
    fn parse(raw: &[u8]) -> QaResult<Self> {
        serde_json::from_slice::<Value>(raw)
            .ok()
            .filter(Value::is_object)
            .map(Self)
            .ok_or_else(|| QaError::invalid("Expected a JSON object"))
    }

    fn optional<'a, T>(
        &'a self,
        key: &str,
        parse: impl FnOnce(&'a Value) -> Option<T>,
    ) -> QaResult<Option<T>> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(field) => parse(field)
                .map(Some)
                .ok_or_else(|| QaError::invalid(&format!("Invalid {key}"))),
        }
    }

    fn string(&self, key: &str) -> QaResult<Option<&str>> {
        self.optional(key, Value::as_str)
    }

    fn required_string(&self, key: &str) -> QaResult<&str> {
        self.string(key)?
            .ok_or_else(|| QaError::invalid(&format!("Missing {key}")))
    }

    pub fn number(&self, key: &str) -> QaResult<Option<f64>> {
        self.optional(key, Value::as_f64)
    }

    fn required_number(&self, key: &str) -> QaResult<f64> {
        self.number(key)?
            .ok_or_else(|| QaError::invalid(&format!("Missing {key}")))
    }

    fn u64_opt(&self, key: &str) -> QaResult<Option<u64>> {
        self.optional(key, Value::as_u64)
    }

    fn selector(&self) -> QaResult<UiSelector> {
        let target = match self.0.get("selector") {
            Some(Value::Object(_)) => &self.0["selector"],
            Some(Value::Null) | None => &self.0,
            Some(_) => return Err(QaError::invalid("Invalid selector")),
        };
        let get_str = |key: &str| -> QaResult<Option<String>> {
            match target.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v
                    .as_str()
                    .map(|s| Some(s.to_string()))
                    .ok_or_else(|| QaError::invalid(&format!("Invalid {key}"))),
            }
        };
        Ok(UiSelector {
            text: get_str("text")?,
            content_desc: get_str("contentDesc")?,
            resource_id: get_str("resourceId")?,
            class_name: get_str("className")?,
            package_name: get_str("packageName")?,
        })
    }

    fn mobile_element_action(&self) -> QaResult<ElementAction> {
        let kind = self
            .string("action")?
            .or(self.string("kind")?)
            .ok_or_else(|| QaError::invalid("Missing action"))?;
        match kind {
            "tap" => Ok(ElementAction::Tap {
                selector: self.selector()?,
            }),
            "input" => {
                let has_nested_selector = matches!(self.0.get("selector"), Some(Value::Object(_)));
                let text = self
                    .string("inputText")?
                    .or(self.string("value")?)
                    .or(if has_nested_selector {
                        self.string("text")?
                    } else {
                        None
                    })
                    .ok_or_else(|| QaError::invalid("Missing inputText"))?
                    .to_string();
                Ok(ElementAction::Input {
                    selector: self.selector()?,
                    text,
                })
            }
            "wait" => Ok(ElementAction::Wait {
                selector: self.selector()?,
                timeout_ms: self.u64_opt("timeoutMs")?.unwrap_or(5_000),
                poll_interval_ms: self.u64_opt("pollIntervalMs")?.unwrap_or(400),
            }),
            "scroll" => {
                let direction =
                    ScrollDirection::parse(self.string("direction")?.unwrap_or("down"))?;
                let max_swipes = self
                    .u64_opt("maxSwipes")?
                    .map(|n| u8::try_from(n).map_err(|_| QaError::invalid("Invalid maxSwipes")))
                    .transpose()?
                    .unwrap_or(5);
                Ok(ElementAction::Scroll {
                    selector: self.selector()?,
                    direction,
                    max_swipes,
                })
            }
            "launch_app" => Ok(ElementAction::LaunchApp {
                package: self.required_string("package")?.to_string(),
                activity: self.string("activity")?.map(str::to_string),
            }),
            _ => Err(QaError::invalid("Unknown mobile element action")),
        }
    }

    fn assertions(&self) -> QaResult<Assertions<'_>> {
        Ok(Assertions {
            text_contains: self.string("textContains")?,
            selector_visible: self.string("selectorVisible")?,
            no_console_errors: self.optional("noConsoleErrors", Value::as_bool)?,
        })
    }

    fn browser_input(&self) -> QaResult<Input<'_>> {
        match self.required_string("kind")? {
            "click" => Ok(Input::Click {
                x: self.required_number("x")?,
                y: self.required_number("y")?,
            }),
            "wheel" => Ok(Input::Wheel {
                x: self.number("x")?.unwrap_or_default(),
                y: self.number("y")?.unwrap_or_default(),
                delta_y: self.required_number("deltaY")?,
            }),
            "text" => Ok(Input::Text(self.required_string("text")?)),
            "key" => Key::parse(self.required_string("key")?).map(Input::Key),
            "back" => Ok(Input::Back),
            "reload" => Ok(Input::Reload),
            _ => Err(QaError::invalid("Unknown browser input kind")),
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::watch;

    use super::*;

    #[tokio::test]
    async fn mobile_boot_route_validates_platform_and_device_ids() {
        let dir = std::env::temp_dir().join(format!("qa-routes-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (_tx, rx) = watch::channel(false);
        let manager = QaBrowserManager::start(&dir, rx).unwrap();

        let bad_platform = handle(
            &Method::POST,
            "/api/qa/mobile/devices/windows/dev-1/boot",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(bad_platform.status, StatusCode::BAD_REQUEST);

        let bad_android = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/avd:-inject/boot",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(bad_android.status, StatusCode::BAD_REQUEST);

        let bad_ios = handle(
            &Method::POST,
            "/api/qa/mobile/devices/ios/not-a-uuid/boot",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(bad_ios.status, StatusCode::BAD_REQUEST);

        let missing = handle(
            &Method::GET,
            "/api/qa/mobile/devices/android/avd:Medium_Phone/boot",
            None,
            &manager,
            None,
            b"",
        )
        .await;
        assert!(missing.is_none());

        let bad_windowless_type = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/avd:Medium_Phone/boot",
            None,
            &manager,
            None,
            br#"{"windowless":"yes"}"#,
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(bad_windowless_type.status, StatusCode::BAD_REQUEST);

        let ios_windowless = handle(
            &Method::POST,
            "/api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/boot",
            None,
            &manager,
            None,
            br#"{"windowless":true}"#,
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(ios_windowless.status, StatusCode::BAD_REQUEST);

        let already_running = boot_response_payload(
            Platform::Android,
            "avd:Medium_Phone",
            true,
            AndroidAvdBootOutcome::AlreadyRunning {
                serial: "emulator-5554".to_string(),
            },
        );
        assert_eq!(already_running["booting"], false);
        assert_eq!(already_running["alreadyRunning"], true);
        assert!(already_running.get("windowless").is_none());
        assert_eq!(already_running["serial"], "emulator-5554");

        let already_booting = boot_response_payload(
            Platform::Android,
            "avd:Medium_Phone",
            true,
            AndroidAvdBootOutcome::AlreadyBooting {
                serial: String::new(),
            },
        );
        assert_eq!(already_booting["booting"], true);
        assert_eq!(already_booting["alreadyRunning"], false);
        assert_eq!(already_booting["alreadyBooting"], true);
        assert!(already_booting.get("windowless").is_none());
        assert!(already_booting.get("serial").is_none());

        let launched_windowless = boot_response_payload(
            Platform::Android,
            "avd:Medium_Phone",
            true,
            AndroidAvdBootOutcome::Launched,
        );
        assert_eq!(launched_windowless["booting"], true);
        assert_eq!(launched_windowless["windowless"], true);

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn new_mobile_routes_validate_query_ios_blocked_and_injection() {
        let dir = std::env::temp_dir().join(format!("qa-routes-mobile-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (_tx, rx) = watch::channel(false);
        let manager = QaBrowserManager::start(&dir, rx).unwrap();

        let missing_pkg = handle(
            &Method::GET,
            "/api/qa/mobile/devices/android/emulator-5554/framestats",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(missing_pkg.status, StatusCode::BAD_REQUEST);

        let injected_pkg = handle(
            &Method::GET,
            "/api/qa/mobile/devices/android/emulator-5554/framestats",
            Some("package=com.bad;id"),
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(injected_pkg.status, StatusCode::BAD_REQUEST);

        let ios_hierarchy = handle(
            &Method::GET,
            "/api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/hierarchy",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(ios_hierarchy.status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(ios_hierarchy.code, "capability_unavailable");
        assert_eq!(ios_hierarchy.message, IOS_HIERARCHY_BLOCKED_REASON);

        let ios_baseline = handle(
            &Method::POST,
            "/api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/baseline",
            None,
            &manager,
            None,
            b"{}",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(ios_baseline.status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(ios_baseline.message, IOS_BASELINE_BLOCKED_REASON);

        let ios_framestats = handle(
            &Method::GET,
            "/api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/framestats",
            Some("package=com.example.app"),
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(ios_framestats.status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(ios_framestats.message, IOS_FRAMESTATS_BLOCKED_REASON);

        let ios_bad_bundle = handle(
            &Method::POST,
            "/api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/launch",
            None,
            &manager,
            None,
            br#"{"bundleId":"com.bad;whoami"}"#,
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(ios_bad_bundle.status, StatusCode::BAD_REQUEST);

        let missing_baseline = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/emulator-5554/compare",
            None,
            &manager,
            None,
            b"{}",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(missing_baseline.status, StatusCode::NOT_FOUND);
        assert_eq!(missing_baseline.code, "baseline_not_found");

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mobile_shutdown_route_validates_platform_and_blocks_physical_android() {
        let dir = std::env::temp_dir().join(format!("qa-routes-shutdown-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (_tx, rx) = watch::channel(false);
        let manager = QaBrowserManager::start(&dir, rx).unwrap();

        let bad_platform = handle(
            &Method::POST,
            "/api/qa/mobile/devices/web/emulator-5554/shutdown",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(bad_platform.status, StatusCode::BAD_REQUEST);

        let physical_android = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/R3CW123456/shutdown",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(physical_android.status, StatusCode::BAD_REQUEST);
        assert!(
            physical_android
                .message
                .contains("Only Android emulators can be shut down")
        );

        let stopped_avd = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/avd:Medium_Phone/shutdown",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(stopped_avd.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            stopped_avd.capability,
            Some((Capability::QaMobileTooling, Reason::MissingDependency))
        );

        let bad_ios = handle(
            &Method::POST,
            "/api/qa/mobile/devices/ios/not-a-uuid/shutdown",
            None,
            &manager,
            None,
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(bad_ios.status, StatusCode::BAD_REQUEST);

        let wrong_method = handle(
            &Method::GET,
            "/api/qa/mobile/devices/android/emulator-5554/shutdown",
            None,
            &manager,
            None,
            b"",
        )
        .await;
        assert!(wrong_method.is_none());

        let scoped = ["proj-a".to_string()];
        let scoped_boot = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/avd:Medium_Phone/boot",
            None,
            &manager,
            Some(&scoped),
            br#"{"windowless":true}"#,
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(scoped_boot.status, StatusCode::FORBIDDEN);

        let scoped_shutdown = handle(
            &Method::POST,
            "/api/qa/mobile/devices/android/emulator-5554/shutdown",
            None,
            &manager,
            Some(&scoped),
            b"",
        )
        .await
        .unwrap()
        .err()
        .unwrap();
        assert_eq!(scoped_shutdown.status, StatusCode::FORBIDDEN);

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
