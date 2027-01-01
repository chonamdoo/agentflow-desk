use desk_protocol::{DeskClient, DeskConfig};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, rt, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::remote_login_modal::{
    ListenerStatus, LoginAccount, LoginChoice, LoginHost, LoginOrigin, LoginUpdate,
    RemoteLoginModal, RemoteLoginRequest,
};

const SOURCES: &[&str] = &["remote_login_modal.rs"];
const LONG_HOST: &str = "서울 리전 팀 공용 빌드와 야간 자동화 전용 클라우드 컴퓨터";
const PAGE: &str = "https://login.example.com/authorize";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(RemoteLoginModal, SOURCES;
    "terms", Typical, terms, || sv(&["확인하고 로그인", "취소"]), None;
    "device-code", Typical, device_code, || sv(&["ABCD-1234", "코드 복사하고 열기", "코드만 복사", "취소"]), None;
    "browser", Typical, browser, || sv(&["브라우저에서 로그인", "직접 주소 붙여넣기", "취소"]), None;
    "paste", Dense, paste, || sv(&["주소 보내기", "브라우저에서 로그인", "취소"]), None;
    "verifying", Busy, verifying, || sv(&["계정을 확인하는 중", "취소"]), None;
    "connected", Typical, connected, || sv(&["연결됐어요", "대화로 돌아가기"]), None;
    "failed", Blocked, failed, || sv(&["로그인하지 못했어요", "다시 시도", "닫기"]), None;
    "stale", Blocked, stale, || sv(&["다시 시도", "다시 확인", "닫기"]), None;
    "long-text", LongText, long_text, || sv(&["ABCD-1234", "코드 복사하고 열기"]), None;
);

fn session(extra: serde_json::Value) -> LoginUpdate {
    let mut body = serde_json::json!({
        "attemptId": "attempt-demo",
        "accountId": "account-demo",
        "state": "awaiting_user",
        "interaction": "host_browser",
        "expiresAt": "2099-01-01T00:00:00Z",
        "verificationState": "unverified",
    });
    if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        body.extend(extra.clone());
    }
    LoginUpdate::Session(Box::new(
        serde_json::from_value(body).expect("demo login session"),
    ))
}

fn terms(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, "내 클라우드", None)
}

fn device_code(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, "내 클라우드", Some(device_updates()))
}

fn device_updates() -> Vec<LoginUpdate> {
    vec![session(serde_json::json!({
        "interaction": "device_code",
        "expiresAt": "invalid-demo-time",
        "deviceUserCode": "ABCD-1234",
        "deviceVerificationUrl": PAGE,
    }))]
}

fn browser(fx: &mut FixtureCx) -> GalleryView {
    let page = session(serde_json::json!({ "authorizationUrl": PAGE }));
    modal(fx, "내 클라우드", Some(vec![page]))
}

fn paste(fx: &mut FixtureCx) -> GalleryView {
    let page = session(serde_json::json!({ "authorizationUrl": PAGE }));
    modal(
        fx,
        "내 클라우드",
        Some(vec![
            page,
            LoginUpdate::Listener(ListenerStatus::PasteNeeded),
        ]),
    )
}

fn verifying(fx: &mut FixtureCx) -> GalleryView {
    let state = session(serde_json::json!({ "state": "verifying" }));
    modal(fx, "내 클라우드", Some(vec![state]))
}

fn connected(fx: &mut FixtureCx) -> GalleryView {
    let state = session(serde_json::json!({
        "state": "succeeded",
        "verificationState": "verified",
    }));
    modal(fx, "내 클라우드", Some(vec![state]))
}

fn failed(fx: &mut FixtureCx) -> GalleryView {
    let state = session(serde_json::json!({ "state": "failed" }));
    modal(fx, "내 클라우드", Some(vec![state]))
}

fn stale(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, "내 클라우드", Some(vec![LoginUpdate::Gone]))
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, LONG_HOST, Some(device_updates()))
}

fn modal(fx: &mut FixtureCx, host: &'static str, updates: Option<Vec<LoginUpdate>>) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = RemoteLoginModal::new(cx);
        modal.set_theme(theme, cx);
        let config = DeskConfig::new("http://127.0.0.1:9", "gallery-login-token-0123456789")
            .expect("demo config");
        modal.open(
            RemoteLoginRequest {
                first_login: Default::default(),
                origin: LoginOrigin::Composer,
                host: LoginHost {
                    label: host.to_string(),
                    terms_id: Some("host-demo".to_string()),
                },
                choices: vec![LoginChoice {
                    provider_id: "fourth_cli".to_string(),
                    display_name: "Fourth".to_string(),
                    account: LoginAccount::Existing("account-demo".to_string()),
                }],
                registry_path: None,
                client: DeskClient::new(config).expect("demo client"),
                runtime: rt().handle().clone(),
            },
            cx,
        );
        if let Some(updates) = updates {
            modal.preview(updates);
        }
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
