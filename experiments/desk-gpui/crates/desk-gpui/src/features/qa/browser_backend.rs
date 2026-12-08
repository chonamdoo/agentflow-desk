use std::sync::Arc;

use desk_protocol::qa_browser::{
    QaBrowserAssertRequest, QaBrowserAssertResponse, QaBrowserCreateRequest, QaBrowserDiagnostics,
    QaBrowserInput, QaBrowserNavigateRequest, QaBrowserPreset, QaBrowserSessionSummary,
    QaBrowserSessionsResponse, QaBrowserViewportRequest, QaMobileDevicesResponse, QaMobileInput,
};
use desk_protocol::{DeskClient, DeskError, QaPlatform};

use super::browser_frame::BrowserFrame;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserTarget {
    Web(String),
    Device(QaPlatform, String),
}

pub enum BrowserAction {
    Navigate(String),
    Viewport(QaBrowserPreset),
    Input(QaBrowserInput),
    Assert(QaBrowserAssertRequest),
    Close,
}

pub enum BrowserCommand {
    Discover,
    Start(QaBrowserCreateRequest),
    Web(String, BrowserAction),
    DeviceInput(QaPlatform, String, QaMobileInput),
    BootDevice(QaPlatform, String),
    ShutdownDevice(QaPlatform, String),
    Poll(BrowserTarget, Option<Arc<[u8]>>),
}

pub enum BrowserUpdate {
    Inventory {
        browsers: Result<QaBrowserSessionsResponse, String>,
        devices: Result<QaMobileDevicesResponse, String>,
    },
    WebInventory(Result<QaBrowserSessionsResponse, String>),
    MobileInventory(Result<QaMobileDevicesResponse, String>),
    Session(QaBrowserSessionSummary),
    Closed(String),
    Assertion(QaBrowserAssertResponse),
    DeviceInputAccepted,
    DeviceBootRequested,
    DeviceShutdownRequested(QaPlatform, String),
    Preview {
        frame: Result<Option<BrowserFrame>, String>,
        diagnostics: Option<Result<QaBrowserDiagnostics, String>>,
    },
}

pub async fn execute_web_discover(client: &DeskClient) -> BrowserUpdate {
    BrowserUpdate::WebInventory(
        client
            .list_qa_browser_sessions()
            .await
            .map_err(|err| err.to_string()),
    )
}

pub async fn execute_mobile_discover(client: &DeskClient) -> BrowserUpdate {
    BrowserUpdate::MobileInventory(
        client
            .list_qa_mobile_devices()
            .await
            .map_err(|err| err.to_string()),
    )
}

pub async fn execute_web_start(
    client: &DeskClient,
    request: QaBrowserCreateRequest,
) -> Result<BrowserUpdate, String> {
    client
        .create_qa_browser_session(&request)
        .await
        .map(|response| BrowserUpdate::Session(response.session))
        .map_err(|err| err.to_string())
}

pub async fn execute_mobile_input(
    client: &DeskClient,
    platform: QaPlatform,
    id: &str,
    request: QaMobileInput,
) -> Result<BrowserUpdate, String> {
    let response = client
        .send_qa_mobile_input(platform, id, &request)
        .await
        .map_err(|err| err.to_string())?;
    if !response.ok {
        return Err("기기가 입력을 처리하지 못했어요.".to_string());
    }
    Ok(BrowserUpdate::DeviceInputAccepted)
}

pub async fn execute_mobile_boot(
    client: &DeskClient,
    platform: QaPlatform,
    id: &str,
) -> Result<BrowserUpdate, String> {
    let response = client
        .boot_mobile_device(platform, id)
        .await
        .map_err(|_| "기기를 부팅하지 못했어요. 잠시 후 다시 시도해 주세요.".to_string())?;
    if !response.ok {
        return Err("기기를 부팅하지 못했어요.".to_string());
    }
    Ok(BrowserUpdate::DeviceBootRequested)
}

pub async fn execute_mobile_shutdown(
    client: &DeskClient,
    platform: QaPlatform,
    id: String,
) -> Result<BrowserUpdate, String> {
    let response = client
        .shutdown_mobile_device(platform, &id)
        .await
        .map_err(|_| "기기를 종료하지 못했어요. 잠시 후 다시 시도해 주세요.".to_string())?;
    if !response.ok {
        return Err("기기를 종료하지 못했어요.".to_string());
    }
    Ok(BrowserUpdate::DeviceShutdownRequested(platform, id))
}

pub async fn execute_web_action(
    client: &DeskClient,
    id: &str,
    action: BrowserAction,
) -> Result<BrowserUpdate, String> {
    action.execute(client, id).await
}

impl BrowserAction {
    async fn execute(self, client: &DeskClient, id: &str) -> Result<BrowserUpdate, String> {
        let response = match self {
            Self::Navigate(url) => {
                client
                    .navigate_qa_browser(id, &QaBrowserNavigateRequest { url })
                    .await
            }
            Self::Viewport(preset) => {
                client
                    .set_qa_browser_viewport(id, &QaBrowserViewportRequest { preset })
                    .await
            }
            Self::Input(input) => client.send_qa_browser_input(id, &input).await,
            Self::Assert(request) => {
                return client
                    .assert_qa_browser(id, &request)
                    .await
                    .map(BrowserUpdate::Assertion)
                    .map_err(|err| err.to_string());
            }
            Self::Close => {
                let response = client
                    .close_qa_browser_session(id)
                    .await
                    .map_err(|err| err.to_string())?;
                if !response.closed || response.session_id != id {
                    return Err("브라우저 세션 종료를 확인하지 못했어요.".to_string());
                }
                return Ok(BrowserUpdate::Closed(response.session_id));
            }
        }
        .map_err(|err| err.to_string())?;
        if response.session.session_id != id {
            return Err("브라우저 세션 응답이 현재 세션과 일치하지 않아요.".to_string());
        }
        Ok(BrowserUpdate::Session(response.session))
    }
}

pub async fn execute_web_poll(
    client: &DeskClient,
    id: &str,
    previous: Option<Arc<[u8]>>,
) -> BrowserUpdate {
    let shot_fut = client.get_qa_browser_screenshot(id);
    let diag_fut = client.get_qa_browser_diagnostics(id);
    let (bytes, diagnostics) = tokio::join!(shot_fut, diag_fut);
    BrowserUpdate::Preview {
        frame: decode_preview(bytes, previous).await,
        diagnostics: Some(diagnostics.map_err(|err| err.to_string())),
    }
}

pub async fn execute_mobile_poll(
    client: &DeskClient,
    platform: QaPlatform,
    id: &str,
    previous: Option<Arc<[u8]>>,
) -> BrowserUpdate {
    let bytes = client.get_qa_mobile_screenshot(platform, id).await;
    BrowserUpdate::Preview {
        frame: decode_preview(bytes, previous).await,
        diagnostics: None,
    }
}

async fn decode_preview(
    bytes: Result<Vec<u8>, DeskError>,
    previous: Option<Arc<[u8]>>,
) -> Result<Option<BrowserFrame>, String> {
    let bytes = bytes.map_err(|err| err.to_string())?;
    if previous.as_deref() == Some(bytes.as_slice()) {
        return Ok(None);
    }
    tokio::task::spawn_blocking(move || BrowserFrame::decode(bytes))
        .await
        .map_err(|err| err.to_string())?
        .map(Some)
        .map_err(|err| err.to_string())
}
