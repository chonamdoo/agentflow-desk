use std::sync::Arc;

use desk_protocol::{
    HostDeploymentKind, ProviderAccountAuthMode, ProviderDescriptorDto, ProviderRegistry,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::add_account_modal::{AddAccountField, AddAccountModal};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["add_account_modal.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AddAccountModal, SOURCES;
    "typical", Typical, typical, || sv(&["프로바이더 계정 추가", "추가", "취소"]), None;
    "empty", Empty, empty, || sv(&["프로바이더 계정 추가", "추가"]), None;
    "api-key-error", Blocked, api_key_error, || sv(&["프로바이더 계정 추가", "원격 클라우드 호스트에서는 API 키 방식을 사용해 주세요."]), None;
    "long-endpoint", LongText, long_endpoint, || sv(&["프로바이더 계정 추가", "엔드포인트 URL (선택)"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.set_registry(sample_registry());
        m.state.reset(HostDeploymentKind::LocalOther);
        m.state
            .label_composer
            .replace_text_in_range(None, "Claude 개인");
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.set_registry(sample_registry());
        m.state.reset(HostDeploymentKind::LocalOther);
    })
}

fn api_key_error(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.set_registry(sample_registry());
        m.state.reset(HostDeploymentKind::CloudVm);
        m.state
            .label_composer
            .replace_text_in_range(None, "클라우드 API 계정");
        m.state
            .set_auth_mode(ProviderAccountAuthMode::SubscriptionCli);
        m.state.active_field = AddAccountField::ApiKey;
    })
}

fn long_endpoint(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.set_registry(sample_registry());
        m.state.reset(HostDeploymentKind::LocalOther);
        let idx = m
            .state
            .available_provider_kinds()
            .iter()
            .position(|kind| kind == "openai_compat")
            .unwrap_or(0);
        m.state.provider_idx = idx;
        m.state.set_auth_mode(ProviderAccountAuthMode::ApiKey);
        m.state.label_composer.replace_text_in_range(
            None,
            "매우긴계정별칭-사내호환게이트웨이-개발환경용-테스트라벨",
        );
        m.state.endpoint_composer.replace_text_in_range(
            None,
            "https://llm-gateway-internal.example.com/v1/workspaces/team-alpha/chat/completions",
        );
        m.state.active_field = AddAccountField::Endpoint;
    })
}

fn modal_view(fx: &mut FixtureCx, configure: fn(&mut AddAccountModal)) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = AddAccountModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}

fn sample_registry() -> ProviderRegistry {
    ProviderRegistry::new(
        [
            ("claude", "Claude"),
            ("codex", "Codex"),
            ("agy", "Antigravity"),
        ]
        .into_iter()
        .map(|(id, name)| ProviderDescriptorDto {
            id: id.to_string(),
            display_name: name.to_string(),
            ..Default::default()
        })
        .collect(),
    )
}
