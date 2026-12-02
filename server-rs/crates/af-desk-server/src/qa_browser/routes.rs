use std::sync::Arc;

use hyper::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use super::mobile::{self, Platform};
use super::policy::{Viewport, browser_url};
use super::session::{Assertions, Input, Key, Session};
use super::{QaBrowserManager, QaError, QaResult};

pub(crate) async fn handle(
    method: &Method,
    path: &str,
    manager: &Arc<QaBrowserManager>,
    body: &[u8],
) -> Option<QaResult<Reply>> {
    let segments = path
        .strip_prefix("/api/qa/")?
        .split('/')
        .collect::<Vec<_>>();
    let response = match (method, segments.as_slice()) {
        (&Method::GET, ["browser", "sessions"]) => Ok(Reply::ok(manager.list().await)),
        (&Method::POST, ["browser", "sessions"]) => create(manager, body).await,
        (&Method::DELETE, ["browser", "sessions", id]) => close(manager, id).await,
        (
            &Method::POST,
            [
                "browser",
                "sessions",
                id,
                action @ ("navigate" | "viewport" | "input" | "assert"),
            ],
        )
        | (
            &Method::GET,
            [
                "browser",
                "sessions",
                id,
                action @ ("screenshot" | "diagnostics"),
            ],
        ) => session_action(manager, id, action, body).await,
        (&Method::GET, ["mobile", "devices"]) => Ok(Reply::ok(mobile::devices().await)),
        (&Method::GET, ["mobile", "devices", platform, id, "screenshot"]) => {
            mobile_screenshot(platform, id).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "input"]) => {
            mobile_input(platform, id, body).await
        }
        (&Method::POST, ["mobile", "devices", platform, id, "boot"]) => {
            mobile_boot(platform, id).await
        }
        _ => return None,
    };
    Some(response)
}

async fn create(manager: &Arc<QaBrowserManager>, body: &[u8]) -> QaResult<Reply> {
    let body = JsonBody::parse(body)?;
    let url = body.string("url")?.map(browser_url).transpose()?;
    let viewport = Viewport::parse(body.string("preset")?.unwrap_or("desktop"))?;
    body.string("projectId")?;
    let session = manager.create(viewport, url).await?;
    Ok(Reply::Json(
        StatusCode::CREATED,
        json!({"session": session}),
    ))
}

async fn close(manager: &Arc<QaBrowserManager>, id: &str) -> QaResult<Reply> {
    let id = parse_session_id(id)?;
    manager.close(id).await?;
    Ok(Reply::ok(
        json!({"closed": true, "sessionId": id.to_string()}),
    ))
}

async fn session_action(
    manager: &QaBrowserManager,
    id: &str,
    action: &str,
    body: &[u8],
) -> QaResult<Reply> {
    let handle = manager.get(parse_session_id(id)?).await?;
    let mut guard = handle.lock().await;
    let session = guard.as_mut().ok_or_else(QaError::not_found)?;
    session.last_activity = Instant::now();
    let result = match action {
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
        return Err(QaError::unavailable(
            "iOS simulator touch and text input are unavailable",
        ));
    }
    mobile::check_id(platform, id)?;
    let body = JsonBody::parse(body)?;
    match body.required_string("kind")? {
        "tap" => mobile::tap(id, body.required_number("x")?, body.required_number("y")?).await?,
        "text" => mobile::text(id, body.required_string("text")?).await?,
        _ => return Err(QaError::invalid("Unknown mobile input kind")),
    }
    Ok(Reply::ok(json!({"ok": true})))
}

async fn mobile_boot(platform: &str, id: &str) -> QaResult<Reply> {
    let platform = Platform::parse(platform)?;
    mobile::boot(platform, id).await?;
    Ok(Reply::ok(json!({
        "ok": true,
        "platform": platform.name(),
        "deviceId": id,
        "booting": true,
    })))
}

fn parse_session_id(id: &str) -> QaResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| QaError::not_found())
}

pub(crate) enum Reply {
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

    fn number(&self, key: &str) -> QaResult<Option<f64>> {
        self.optional(key, Value::as_f64)
    }

    fn required_number(&self, key: &str) -> QaResult<f64> {
        self.number(key)?
            .ok_or_else(|| QaError::invalid(&format!("Missing {key}")))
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
            &manager,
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
            &manager,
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
            &manager,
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
            &manager,
            b"",
        )
        .await;
        assert!(missing.is_none());

        manager.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
