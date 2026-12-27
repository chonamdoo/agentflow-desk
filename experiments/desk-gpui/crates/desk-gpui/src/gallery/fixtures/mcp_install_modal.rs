use std::sync::Arc;

use desk_protocol::{
    McpCatalogEntry, McpMarketplaceCategory, McpMarketplaceConfigField, McpMarketplaceHostCompat,
    McpMarketplaceHostKind, McpMarketplaceInstallView, McpMarketplacePreviewResponse,
    McpMarketplaceProviderTarget, McpMarketplaceRequiredSecret, McpMarketplaceRiskTier,
    McpMarketplaceTransport, McpMarketplaceTrustTier, McpOAuthAuthStatus, McpOAuthMetadata,
    McpServerSpec, ProviderDescriptorDto, ProviderRegistry,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::mcp_install_modal::{McpInstallCallbacks, McpInstallModal, McpInstallStep};

const SOURCES: &[&str] = &["mcp_install_modal.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(McpInstallModal, SOURCES;
    "configure", Typical, configure, || sv(&["GitHub 설치", "자격 증명 (쓰기 전용 · Vault 0600 암호화 저장)", "네이티브 설정 파일 동기화 (Claude / Codex / Antigravity)", "취소"]), None;
    "confirm", Dense, confirm, || sv(&["GitHub 설치", "실행 내용 및 권한 확인", "외부 서버가 보고한 도구 목록"]), None;
    "incompat-error", Blocked, incompat_error, || sv(&["GitHub 설치", "실행 내용 및 권한 확인", "권한 검증 오류가 발생했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["매우긴사내MCP서버제목-보안게이트웨이연동-01 설치", "사내 워크스페이스 엔드포인트 URL (필수)"]), None;
    "custom", Typical, custom_modal, || sv(&["직접 추가 (Custom MCP)", "전송 방식", "직접 등록"]), None;
    "oauth", Typical, oauth_modal, || sv(&["원격 검색 · OAuth 재등록", "액세스 토큰 (필수)", "OAuth 토큰 저장"]), None;
);

fn configure(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.open(
            sample_entry("GitHub", "저장소·이슈·PR 조회 및 검토 자동화"),
            None,
            vec![
                ("bot-pm".into(), "PM 봇".into()),
                ("bot-qa".into(), "QA 봇".into()),
            ],
        );
        if let Some(buf) = m.state.secret_composers.get_mut("GITHUB_TOKEN") {
            buf.replace_text_in_range(None, "ghp_demo_token_12345");
        }
    })
}

fn confirm(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.open(
            sample_entry("GitHub", "저장소·이슈·PR 조회 및 검토 자동화"),
            None,
            vec![("bot-pm".into(), "PM 봇".into())],
        );
        m.state.target_bot_ids = vec!["bot-pm".into()];
        m.state.preview = Some(sample_preview(true));
        m.state.step = McpInstallStep::Confirm;
        m.state.confirmed_by_owner = true;
    })
}

fn incompat_error(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.open(
            sample_entry("GitHub", "로컬 Mac 전용 브리지"),
            None,
            Vec::new(),
        );
        m.state.preview = Some(sample_preview(false));
        m.state.step = McpInstallStep::Confirm;
        m.state.error_message = Some("권한 검증 오류가 발생했습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        let mut entry = sample_entry(
            "매우긴사내MCP서버제목-보안게이트웨이연동-01",
            "https://mcp.internal.example.com/v2/workspaces/team-alpha/tools/manifest.json 엔드포인트 설정",
        );
        entry.config_fields.push(McpMarketplaceConfigField {
            key: "workspace_url".into(),
            label_ko: "사내 워크스페이스 엔드포인트 URL".into(),
            placeholder: Some("https://mcp.internal.example.com/v2".into()),
            default_value: Some(
                "https://mcp.internal.example.com/v2/workspaces/team-alpha/clusters/prod-kr-01"
                    .into(),
            ),
            required: true,
            kind: "url".into(),
        });
        m.state.open(
            entry,
            None,
            vec![("bot-pm".into(), "매우긴봇이름-PM".into())],
        );
    })
}

fn custom_modal(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.open_custom(
            vec!["github".into()],
            vec![("bot-pm".into(), "PM 봇".into())],
        );
        m.state.custom_name.replace_text_in_range(None, "사내 검색");
        m.state
            .custom_install_id
            .replace_text_in_range(None, "internal-search");
        m.state.custom_command.replace_text_in_range(None, "npx");
        m.state.add_custom_secret_row();
        m.state.custom_secrets[0]
            .key
            .replace_text_in_range(None, "API_KEY");
        m.state.custom_secrets[0]
            .value
            .replace_text_in_range(None, "demo-secret");
    })
}

fn oauth_modal(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        let install = McpMarketplaceInstallView {
            install_id: "remote-search".into(),
            catalog_id: "custom".into(),
            name: "remote-search".into(),
            title_ko: "원격 검색".into(),
            publisher: "custom".into(),
            trust_tier: McpMarketplaceTrustTier::CommunityPinned,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::StreamableHttp,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            pinned_version: "custom".into(),
            enabled: true,
            spec_without_secrets: McpServerSpec::Http {
                url: "https://mcp.example.com/mcp".into(),
                headers: None,
                enabled: None,
            },
            vault_refs: Default::default(),
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: Vec::new(),
            tool_manifest_sha256: None,
            last_test_ok: None,
            last_test_error: None,
            last_tool_count: None,
            discovered_tools: Vec::new(),
            installed_at: 1_700_000_000,
            updated_at: 1_700_000_000,
            owner_confirmed: true,
            oauth: Some(McpOAuthMetadata {
                auth_status: McpOAuthAuthStatus::Expiring,
                has_refresh_token: true,
                expires_at: Some(1_800_000_000_000),
                token_type: Some("Bearer".into()),
                scope: Some("read".into()),
                client_id: Some("client-demo".into()),
                token_endpoint: Some("https://auth.example.com/oauth/token".into()),
                last_refreshed_at: None,
                last_refresh_error_code: None,
            }),
        };
        m.state.open_oauth(&install);
    })
}

fn modal_view(fx: &mut FixtureCx, configure_fn: fn(&mut McpInstallModal)) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = McpInstallModal::new(
            cx,
            McpInstallCallbacks {
                on_request_preview: Arc::new(|_, _| {}),
                on_test_preview: Arc::new(|_, _| {}),
                on_confirm_install: Arc::new(|_, _| {}),
                on_test_custom: Arc::new(|_, _| {}),
                on_confirm_custom_install: Arc::new(|_, _| {}),
                on_save_oauth_token: Arc::new(|_, _, _| {}),
                on_close: Arc::new(|| {}),
            },
        );
        modal.theme_mode = theme;
        modal.state.set_registry(ProviderRegistry::new(vec![
            ProviderDescriptorDto {
                id: "claude".into(),
                display_name: "Claude".into(),
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "codex".into(),
                display_name: "Codex".into(),
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "agy".into(),
                display_name: "Antigravity".into(),
                ..Default::default()
            },
        ]));
        configure_fn(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}

fn sample_entry(title_ko: &str, summary_ko: &str) -> McpCatalogEntry {
    McpCatalogEntry {
        id: "github".into(),
        name: "github".into(),
        title_ko: title_ko.into(),
        summary_ko: summary_ko.into(),
        publisher: "GitHub".into(),
        trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
        category: McpMarketplaceCategory::DevCode,
        transport: McpMarketplaceTransport::Stdio,
        host_compat: McpMarketplaceHostCompat::LocalMac,
        risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
        default_action_classes: vec!["read_remote_verified".into()],
        pinned_package: None,
        command_template: None,
        url_template: None,
        required_secrets: vec![McpMarketplaceRequiredSecret {
            env_or_header: "GITHUB_TOKEN".into(),
            label_ko: "GitHub 토큰".into(),
            kind: "bearer".into(),
            header_name: None,
            required: true,
            help_url: None,
        }],
        config_fields: vec![McpMarketplaceConfigField {
            key: "org".into(),
            label_ko: "조직 이름".into(),
            placeholder: Some("agentflow".into()),
            default_value: Some("agentflow".into()),
            required: false,
            kind: "text".into(),
        }],
        expected_tools_preview: vec!["get_issue".into(), "list_prs".into()],
        tags: vec!["git".into()],
    }
}

fn sample_preview(host_compatible: bool) -> McpMarketplacePreviewResponse {
    McpMarketplacePreviewResponse {
        intent_id: "mcpi_1".into(),
        intent_hash: "a".repeat(64),
        expires_at: 2_000_000_000,
        catalog_id: "github".into(),
        install_id: "github".into(),
        pinned_version: "npm:@modelcontextprotocol/server-github@1.0.0".into(),
        transport: McpMarketplaceTransport::Stdio,
        host_compat: McpMarketplaceHostCompat::LocalMac,
        current_host_kind: if host_compatible {
            McpMarketplaceHostKind::LocalMac
        } else {
            McpMarketplaceHostKind::CloudVm
        },
        host_compatible,
        risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
        default_action_classes: vec!["read_remote_verified".into()],
        resolved_spec_without_secrets: McpServerSpec::Stdio {
            command: "npx".into(),
            args: vec![
                "-y".into(),
                "@modelcontextprotocol/server-github@1.0.0".into(),
            ],
            env: None,
            cwd: None,
            enabled: None,
        },
        required_secrets: Vec::new(),
        target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
        target_bot_ids: vec!["bot-pm".into()],
        policy_epoch: 1,
    }
}
