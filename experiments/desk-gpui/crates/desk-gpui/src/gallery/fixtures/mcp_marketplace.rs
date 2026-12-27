use std::collections::BTreeMap;
use std::sync::Arc;

use desk_protocol::{
    ChannelAllowlistRule, ExternalConnectorKind, ExternalConnectorState, ExternalConnectorStatus,
    McpCatalogEntry, McpMarketplaceCatalogResponse, McpMarketplaceCategory,
    McpMarketplaceHostCompat, McpMarketplaceHostKind, McpMarketplaceInstallView,
    McpMarketplaceProviderTarget, McpMarketplaceRiskTier, McpMarketplaceTransport,
    McpMarketplaceTrustTier, McpOAuthAuthStatus, McpOAuthMetadata, McpServerSpec,
};
use gpui::{AppContext, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::mcp_marketplace_pane::{
    MarketplaceFilterCategory, McpMarketplaceCallbacks, McpMarketplacePane,
};

const SOURCES: &[&str] = &["mcp_marketplace_pane.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(McpMarketplace, SOURCES;
    "typical", Typical, typical, || sv(&["커넥터 · 마켓플레이스", "설치된 MCP 서버 (1)", "GitHub", "정상 · 4도구"]), None;
    "custom-oauth", Typical, custom_oauth, || sv(&["커넥터 · 마켓플레이스", "원격 검색", "직접 추가", "OAuth 연결됨", "OAuth 갱신"]), None;
    "empty", Empty, empty, || sv(&["커넥터 · 마켓플레이스", "검색 조건에 맞는 항목이 없습니다."]), None;
    "dense", Dense, dense, || sv(&["커넥터 · 마켓플레이스", "설치된 MCP 서버 (2)", "GitHub", "Notion"]), None;
    "error", Blocked, error, || sv(&["커넥터 · 마켓플레이스", "카탈로그를 불러오지 못했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["커넥터 · 마켓플레이스", "매우긴사내전용MCP서버이름-통합게이트웨이커넥터-01"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let entries = vec![
        catalog(
            "github",
            "GitHub",
            "저장소·PR·이슈 연동",
            McpMarketplaceCategory::DevCode,
        ),
        catalog(
            "postgres",
            "PostgreSQL",
            "읽기 전용 SQL 분석",
            McpMarketplaceCategory::DataDb,
        ),
    ];
    let installs = vec![install("github", "GitHub", McpMarketplaceCategory::DevCode)];
    let connectors = vec![connector(
        "gm-1",
        ExternalConnectorKind::Gmail,
        "team@agentflow.dev",
    )];
    pane_view(fx, Some(entries), installs, connectors, None, "", None)
}

fn custom_oauth(fx: &mut FixtureCx) -> GalleryView {
    let entries = vec![catalog(
        "github",
        "GitHub",
        "저장소·PR·이슈 연동",
        McpMarketplaceCategory::DevCode,
    )];
    let mut remote = install(
        "remote-search",
        "원격 검색",
        McpMarketplaceCategory::DevCode,
    );
    remote.catalog_id = "custom".into();
    remote.transport = McpMarketplaceTransport::StreamableHttp;
    remote.pinned_version = "custom".into();
    remote.spec_without_secrets = McpServerSpec::Http {
        url: "https://mcp.example.com/mcp".into(),
        headers: None,
        enabled: None,
    };
    remote.oauth = Some(McpOAuthMetadata {
        auth_status: McpOAuthAuthStatus::Connected,
        has_refresh_token: true,
        expires_at: Some(1_800_000_000_000),
        token_type: Some("Bearer".into()),
        scope: Some("read".into()),
        client_id: Some("client-demo".into()),
        token_endpoint: Some("https://auth.example.com/oauth/token".into()),
        last_refreshed_at: None,
        last_refresh_error_code: None,
    });
    pane_view(fx, Some(entries), vec![remote], Vec::new(), None, "", None)
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    pane_view(
        fx,
        Some(Vec::new()),
        Vec::new(),
        Vec::new(),
        Some(MarketplaceFilterCategory::Mcp(
            McpMarketplaceCategory::DevCode,
        )),
        "not-found-query",
        None,
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let entries = vec![
        catalog(
            "github",
            "GitHub",
            "저장소·PR·이슈 연동",
            McpMarketplaceCategory::DevCode,
        ),
        catalog(
            "playwright",
            "Playwright",
            "브라우저 E2E QA 자동화",
            McpMarketplaceCategory::BrowserQa,
        ),
        catalog(
            "notion",
            "Notion",
            "문서·위키 검색 및 요약",
            McpMarketplaceCategory::DocsKnowledge,
        ),
    ];
    let installs = vec![
        install("github", "GitHub", McpMarketplaceCategory::DevCode),
        install("notion", "Notion", McpMarketplaceCategory::DocsKnowledge),
    ];
    let connectors = vec![
        connector("gm-1", ExternalConnectorKind::Gmail, "ops@agentflow.dev"),
        connector("tg-1", ExternalConnectorKind::Telegram, "@ops_bot"),
    ];
    pane_view(fx, Some(entries), installs, connectors, None, "", None)
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    pane_view(
        fx,
        None,
        Vec::new(),
        Vec::new(),
        None,
        "",
        Some("카탈로그를 불러오지 못했습니다.".into()),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let entries = vec![catalog(
        "internal-gw",
        "매우긴사내전용MCP서버이름-통합게이트웨이커넥터-01",
        "https://mcp.internal.example.com/v2/workspaces/team-alpha/tools/manifest.json 엔드포인트 연동",
        McpMarketplaceCategory::DevCode,
    )];
    pane_view(fx, Some(entries), Vec::new(), Vec::new(), None, "", None)
}

fn pane_view(
    fx: &mut FixtureCx,
    entries: Option<Vec<McpCatalogEntry>>,
    installs: Vec<McpMarketplaceInstallView>,
    connectors: Vec<ExternalConnectorStatus>,
    category: Option<MarketplaceFilterCategory>,
    query: &str,
    error_message: Option<String>,
) -> GalleryView {
    let theme = fx.theme;
    let query = query.to_string();
    let pane = fx.app.new(|cx| {
        let mut pane = McpMarketplacePane::new(
            cx,
            McpMarketplaceCallbacks {
                on_refresh: Arc::new(|| {}),
                on_open_custom_install: Arc::new(|| {}),
                on_open_install: Arc::new(|_, _| {}),
                on_open_oauth: Arc::new(|_| {}),
                on_refresh_oauth: Arc::new(|_| {}),
                on_test_install: Arc::new(|_| {}),
                on_toggle_install: Arc::new(|_, _| {}),
                on_uninstall: Arc::new(|_| {}),
                on_open_connector_wizard: Arc::new(|_| {}),
            },
        );
        pane.theme_mode = theme;
        pane.installs_loaded = entries.is_some();
        pane.catalog = entries.map(|entries| McpMarketplaceCatalogResponse {
            entries,
            source: "bundled".into(),
            current_host_kind: McpMarketplaceHostKind::LocalMac,
            remote_updated_at: None,
        });
        pane.installs = installs;
        pane.connectors = connectors;
        pane.selected_category = category;
        if !query.is_empty() {
            pane.search_composer.replace_text_in_range(None, &query);
        }
        pane.error_message = error_message;
        pane
    });
    let scroll = ScrollHandle::new();
    Box::new(move || {
        centered_scroll(
            "gallery-mcp-marketplace-scroll",
            &scroll,
            theme,
            div().w_full().max_w(px(760.0)).child(pane.clone()),
        )
    })
}

fn catalog(
    id: &str,
    title_ko: &str,
    summary_ko: &str,
    category: McpMarketplaceCategory,
) -> McpCatalogEntry {
    McpCatalogEntry {
        id: id.into(),
        name: id.into(),
        title_ko: title_ko.into(),
        summary_ko: summary_ko.into(),
        publisher: "Official".into(),
        trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
        category,
        transport: McpMarketplaceTransport::Stdio,
        host_compat: McpMarketplaceHostCompat::Both,
        risk_tier: McpMarketplaceRiskTier::ReadOnly,
        default_action_classes: vec!["read_remote_verified".into()],
        pinned_package: None,
        command_template: None,
        url_template: None,
        required_secrets: Vec::new(),
        config_fields: Vec::new(),
        expected_tools_preview: vec!["search".into()],
        tags: vec![id.into()],
    }
}

fn install(
    id: &str,
    title_ko: &str,
    category: McpMarketplaceCategory,
) -> McpMarketplaceInstallView {
    McpMarketplaceInstallView {
        install_id: id.into(),
        catalog_id: id.into(),
        name: id.into(),
        title_ko: title_ko.into(),
        publisher: "Official".into(),
        trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
        category,
        transport: McpMarketplaceTransport::Stdio,
        risk_tier: McpMarketplaceRiskTier::ReadOnly,
        pinned_version: "npm:@mcp/server@1.0.0".into(),
        enabled: true,
        spec_without_secrets: McpServerSpec::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@mcp/server@1.0.0".into()],
            env: None,
            cwd: None,
            enabled: None,
        },
        vault_refs: BTreeMap::new(),
        target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
        target_bot_ids: Vec::new(),
        tool_manifest_sha256: None,
        last_test_ok: Some(true),
        last_test_error: None,
        last_tool_count: Some(4),
        discovered_tools: Vec::new(),
        installed_at: 1_700_000_000,
        updated_at: 1_700_000_000,
        owner_confirmed: true,
        oauth: None,
    }
}

fn connector(id: &str, kind: ExternalConnectorKind, account: &str) -> ExternalConnectorStatus {
    ExternalConnectorStatus {
        id: id.into(),
        kind,
        label: account.into(),
        transport_mode: kind.default_transport(),
        state: ExternalConnectorState::Connected,
        has_credentials: true,
        credential_fingerprint: Some("a1b2c3".into()),
        account_label: Some(account.into()),
        scopes: vec!["read".into()],
        allowlist: ChannelAllowlistRule::default(),
        auto_receive: None,
        polling_active: None,
        bound_bot_count: 1,
        last_inbound_at: None,
        last_outbound_at: None,
        last_error: None,
        updated_at: "2026-12-07T00:00:00Z".into(),
    }
}
