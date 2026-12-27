use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    AgentConfigFileContent, AgentConfigFileDescriptor, AgentHookItem, AgentMcpServerItem,
    AgentSkillItem, ChannelActionTicket, ChannelIngressResponse, ChannelPairingRecord,
    ConnectorGateState, ConnectorTransportMode, ExternalConnectorKind, ExternalConnectorState,
    ExternalConnectorStatus, LoadedSessionAgentConfig, McpConnectorSummary,
    UnifiedConnectorsResponse,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, Entity, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};

use crate::agent_config_pane::{
    AgentConfigPane, AgentConfigProjectRef, AgentConfigSessionRef, AgentConfigSnapshotData,
    AgentConfigTab,
};
use crate::channels_ops_view::{ChannelsOpsTab, ChannelsOpsView, TicketsLoadState};
use crate::connections_pane::{ConnectionsPane, ConnectionsPaneCallbacks, ConnectionsTab};
use crate::theme::{ThemeMode, ThemePalette, space};

const SIDEBAR_WIDTH_PX: f32 = 250.0;
const VIEWPORT_SPECS: [(&str, f32, f32); 3] = [
    ("900x640", 900.0, 640.0),
    ("1024x700", 1024.0, 700.0),
    ("1280x800", 1280.0, 800.0),
];

fn sample_agent_files() -> (Vec<AgentConfigFileDescriptor>, AgentConfigFileContent) {
    let files = vec![
        AgentConfigFileDescriptor {
            root: "claude".to_string(),
            path: "CLAUDE.md".to_string(),
            exists: true,
            provider: Some("claude".to_string()),
            scope: Some("user".to_string()),
            kind: Some("memory".to_string()),
            name: Some("CLAUDE.md".to_string()),
            ..Default::default()
        },
        AgentConfigFileDescriptor {
            root: "codex".to_string(),
            path: "AGENTS.md".to_string(),
            exists: true,
            provider: Some("codex".to_string()),
            scope: Some("user".to_string()),
            kind: Some("memory".to_string()),
            name: Some("AGENTS.md".to_string()),
            ..Default::default()
        },
        AgentConfigFileDescriptor {
            root: "project".to_string(),
            path: "rules/korean-ui-layout.md".to_string(),
            exists: false,
            provider: Some("claude".to_string()),
            scope: Some("project".to_string()),
            kind: Some("rule".to_string()),
            name: Some("korean-ui-layout.md".to_string()),
            ..Default::default()
        },
    ];
    let loaded = AgentConfigFileContent {
        root: "claude".to_string(),
        path: "CLAUDE.md".to_string(),
        exists: true,
        content: "# 에이전트 기본 지침\n\n- 모든 응답은 한국어로 명확하게 작성합니다.\n- 변경 후 테스트를 실행합니다.\n".to_string(),
        sha256: "0123456789abcdef0123456789abcdef".to_string(),
        ..Default::default()
    };
    (files, loaded)
}

fn sample_mcp_servers() -> Vec<AgentMcpServerItem> {
    vec![
        AgentMcpServerItem {
            name: "filesystem".to_string(),
            provider: "claude".to_string(),
            scope: "user".to_string(),
            transport: "stdio".to_string(),
            command: "npx".to_string(),
            args: vec![
                "-y".to_string(),
                "@modelcontextprotocol/server-filesystem".to_string(),
                "/Users/operator/workspace".to_string(),
            ],
            url: String::new(),
            enabled: true,
            file: "~/.claude.json".to_string(),
            raw: serde_json::json!({}),
        },
        AgentMcpServerItem {
            name: "docs-http".to_string(),
            provider: "agentflow".to_string(),
            scope: "project".to_string(),
            transport: "http".to_string(),
            command: String::new(),
            args: Vec::new(),
            url: "https://mcp.localhost/v1/sse".to_string(),
            enabled: false,
            file: ".mcp.json".to_string(),
            raw: serde_json::json!({}),
        },
    ]
}

fn sample_hooks() -> Vec<AgentHookItem> {
    vec![AgentHookItem {
        provider: "claude".to_string(),
        scope: "project".to_string(),
        event: "PreToolUse".to_string(),
        matcher: Some("Bash".to_string()),
        command: Some("sh tools/check-safe-cmd.sh".to_string()),
        handler: None,
        file: Some(".claude/settings.json".to_string()),
        enabled: Some(true),
    }]
}

fn sample_skills() -> Vec<AgentSkillItem> {
    vec![AgentSkillItem {
        name: "release-verify".to_string(),
        provider: "claude".to_string(),
        enabled: Some(true),
        visibility: Some("on".to_string()),
        path: Some("skills/release-verify/SKILL.md".to_string()),
    }]
}

fn sample_loaded_session() -> LoadedSessionAgentConfig {
    LoadedSessionAgentConfig {
        session_id: "sess-alpha-1".to_string(),
        provider: "claude".to_string(),
        mcp_servers: serde_json::json!([
            { "name": "filesystem", "transport": "stdio" }
        ]),
        files: vec![serde_json::json!({ "path": "CLAUDE.md" })],
        hooks: vec![],
        skills: vec![],
    }
}

fn sample_channel_ops() -> (
    Vec<ChannelPairingRecord>,
    Vec<ChannelPairingRecord>,
    Vec<ChannelActionTicket>,
    ChannelIngressResponse,
) {
    let pairings = vec![ChannelPairingRecord {
        id: "pair-active-1".to_string(),
        status: Some("confirmed".to_string()),
        provider: Some("telegram".to_string()),
        sender_id: Some("tg_operator_42".to_string()),
        display_name: Some("운영자 모바일 단말".to_string()),
        scopes: vec!["board:read".to_string(), "action:approve".to_string()],
        allowed_projects: vec!["proj-core".to_string()],
        ..Default::default()
    }];
    let pending = vec![ChannelPairingRecord {
        id: "pair-pending-1".to_string(),
        pairing_id: Some("pair-pending-1".to_string()),
        status: Some("pending".to_string()),
        provider: Some("slack".to_string()),
        sender_id: Some("U019283".to_string()),
        display_name: Some("배포 알림 채널".to_string()),
        requested_scopes: vec!["board:read".to_string()],
        ..Default::default()
    }];
    let tickets = vec![ChannelActionTicket {
        action_id: "act_8842_verify".to_string(),
        record_id: "pair-active-1".to_string(),
        provider: "telegram".to_string(),
        channel_id: "chat-ops-1".to_string(),
        project: "proj-core".to_string(),
        run: "run-2026-11-30".to_string(),
        action_key: "approve-deploy".to_string(),
        op: "approve".to_string(),
        created_at: "2026-11-30T09:00:00Z".to_string(),
        expires_at: "2026-11-30T09:15:00Z".to_string(),
        ..Default::default()
    }];
    let ingress = ChannelIngressResponse {
        ok: true,
        channels: vec![serde_json::json!({ "provider": "telegram" })],
        email_approval_enabled: false,
        ..Default::default()
    };
    (pairings, pending, tickets, ingress)
}

fn measure_element_children(
    window: &mut Window,
    cx: &mut App,
    pane_w: f32,
    pane_h: f32,
    element: gpui::Div,
) -> (Bounds<Pixels>, Vec<Bounds<Pixels>>) {
    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let outer_cap = Rc::clone(&outer_slot);
    let children_cap = Rc::clone(&children_slot);

    let measured = element.on_children_prepainted(move |children, _, _| {
        children_cap.borrow_mut().extend(children);
    });
    let mut root = div()
        .w(px(pane_w))
        .h(px(pane_h))
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *outer_cap.borrow_mut() = Some(first);
            }
        })
        .child(measured)
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(pane_w)),
        AvailableSpace::Definite(px(pane_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let outer = outer_slot
        .borrow()
        .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))));
    let children = children_slot.borrow().clone();
    (outer, children)
}

fn verify_bounds_no_clipping(
    label: &str,
    pane_w: f32,
    outer: Bounds<Pixels>,
    children: &[Bounds<Pixels>],
    failures: &mut Vec<String>,
) {
    let outer_w = f32::from(outer.size.width);
    let outer_h = f32::from(outer.size.height);
    if outer_w <= 0.0 || outer_h <= 0.0 {
        failures.push(format!(
            "{label}: zero outer dimensions ({outer_w}x{outer_h})"
        ));
        return;
    }
    if f32::from(outer.right()) > pane_w + 0.5 || f32::from(outer.left()) < -0.5 {
        failures.push(format!(
            "{label}: outer bounds [{}, {}] overflow pane width {pane_w}",
            f32::from(outer.left()),
            f32::from(outer.right())
        ));
    }
    if children.is_empty() {
        failures.push(format!("{label}: expected non-empty prepainted children"));
    }
    if let (Some(first), Some(last)) = (children.first(), children.last()) {
        let top_pad = f32::from(first.top()) - f32::from(outer.top());
        let bottom_pad = f32::from(outer.bottom()) - f32::from(last.bottom());
        if (top_pad - bottom_pad).abs() > 1.5 {
            failures.push(format!(
                "{label}: asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
            ));
        }
    }
    for (idx, child) in children.iter().enumerate() {
        let cw = f32::from(child.size.width);
        let ch = f32::from(child.size.height);
        if cw <= 0.0 || ch <= 0.0 {
            failures.push(format!("{label} child[{idx}]: zero size ({cw}x{ch})"));
        }
        if f32::from(child.right()) > pane_w + 0.5 || f32::from(child.left()) < -0.5 {
            failures.push(format!(
                "{label} child[{idx}]: horizontal overflow [{}, {}] > {pane_w}",
                f32::from(child.left()),
                f32::from(child.right())
            ));
        }
    }
}

fn audit_agent_config_registry(count: usize) -> desk_protocol::ProviderRegistry {
    let make = |id: &str, name: &str, root: Option<&str>, sync_path: &str| {
        desk_protocol::ProviderDescriptorDto {
            id: id.to_string(),
            display_name: name.to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: name.to_string(),
            setup_subtitle: String::new(),
            login_command: None,
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: desk_protocol::ModelRefreshDto::Background,
            capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
            cli_sync_supported: true,
            cli_sync_path: Some(sync_path.to_string()),
            config_root: root.map(str::to_string),
            ..Default::default()
        }
    };
    let mut items = Vec::new();
    if count >= 3 {
        items.push(make(
            "claude",
            "Claude",
            Some("claude"),
            ".claude/CLAUDE.md",
        ));
        items.push(make("codex", "Codex", Some("codex"), ".codex/AGENTS.md"));
        items.push(make("agy", "Antigravity", None, ".gemini/GEMINI.md"));
    }
    if count >= 4 {
        items.push(make("acme", "Acme CLI", Some("acme"), ".acme/ACME.md"));
    }
    desk_protocol::ProviderRegistry::new(items)
}

fn run_all_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    let mut measured_count = 0usize;

    let agent_pane: Entity<AgentConfigPane> = cx.new(|cx| {
        let mut p = AgentConfigPane::new(cx);
        let (files, loaded_file) = sample_agent_files();
        p.sync_workspace_context(
            vec![AgentConfigProjectRef {
                id: "proj-core".to_string(),
                name: "AgentFlow Core".to_string(),
            }],
            vec![AgentConfigSessionRef {
                id: "sess-alpha-1".to_string(),
                title: "UI 레이아웃 검증 세션".to_string(),
                provider: "claude".to_string(),
            }],
            Some("sess-alpha-1"),
            cx,
        );
        p.set_snapshot_data(
            AgentConfigSnapshotData {
                files,
                loaded_file: Some(loaded_file),
                mcp_servers: sample_mcp_servers(),
                hooks: sample_hooks(),
                skills: sample_skills(),
                loaded_session: Some(sample_loaded_session()),
            },
            cx,
        );
        p
    });

    let ops_view: Entity<ChannelsOpsView> = cx.new(|cx| {
        let mut v = ChannelsOpsView::new(cx);
        let (pairings, pending, tickets, ingress) = sample_channel_ops();
        v.set_snapshot_data(pairings, pending, tickets, Some(ingress), cx);
        v
    });

    let ops_unavailable_view: Entity<ChannelsOpsView> = cx.new(|cx| {
        let mut v = ChannelsOpsView::new(cx);
        let (pairings, pending, _, ingress) = sample_channel_ops();
        v.set_snapshot_data(pairings, pending, Vec::new(), Some(ingress), cx);
        v.set_tickets_load_state(
            TicketsLoadState::Unavailable(
                "HTTP 501: This feature is not supported on this platform.".to_string(),
            ),
            cx,
        );
        v
    });

    let ops_failed_view: Entity<ChannelsOpsView> = cx.new(|cx| {
        let mut v = ChannelsOpsView::new(cx);
        let (pairings, pending, _, ingress) = sample_channel_ops();
        v.set_snapshot_data(pairings, pending, Vec::new(), Some(ingress), cx);
        v.set_tickets_load_state(
            TicketsLoadState::Failed(
                "http error 500: {\"error\":{\"code\":\"internal_error\",\"message\":\"upstream_timeout_without_spaces_0123456789abcdef0123456789abcdef0123456789abcdef\",\"requestId\":\"req-very-long-unspaced-trace-identifier-0001\"}}"
                    .to_string(),
            ),
            cx,
        );
        v
    });

    let conn_pane: Entity<ConnectionsPane> = cx.new(|cx| {
        let mut p = ConnectionsPane::new(
            cx,
            ConnectionsPaneCallbacks {
                on_refresh: Arc::new(|| {}),
                on_open_wizard: Arc::new(|_| {}),
                on_test_connector: Arc::new(|_| {}),
                on_sync_connector: Arc::new(|_| {}),
                on_delete_connector: Arc::new(|_| {}),
                on_open_mobile_pairing: Arc::new(|| {}),
            },
        );
        p.apply_response(
            UnifiedConnectorsResponse {
                connectors: vec![ExternalConnectorStatus {
                    id: "slack-ops".to_string(),
                    kind: ExternalConnectorKind::Slack,
                    label: "Slack Ops".to_string(),
                    transport_mode: ConnectorTransportMode::Socket,
                    state: ExternalConnectorState::Connected,
                    has_credentials: true,
                    credential_fingerprint: Some("abcd1234".to_string()),
                    account_label: Some("OpsTeam".to_string()),
                    scopes: vec!["chat:write".to_string()],
                    allowlist: Default::default(),
                    auto_receive: None,
                    polling_active: None,
                    bound_bot_count: 1,
                    last_inbound_at: None,
                    last_outbound_at: None,
                    last_error: None,
                    updated_at: String::new(),
                }],
                gate: ConnectorGateState::default(),
                mcp_connectors: vec![McpConnectorSummary {
                    bot_id: "bot-1".to_string(),
                    connector_id: "github".to_string(),
                    verified_read_only: true,
                    has_vault_ref: true,
                }],
                oauth_configured_providers: vec![],
            },
            cx,
        );
        p
    });

    for (vp_name, win_w, win_h) in VIEWPORT_SPECS {
        let center_w = win_w - SIDEBAR_WIDTH_PX;
        for (theme_name, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            let palette = ThemePalette::for_mode(mode);

            for (reg_tag, reg_count) in [("0p", 0usize), ("3p", 3), ("4p", 4)] {
                let registry = audit_agent_config_registry(reg_count);
                for tab in AgentConfigTab::ALL {
                    let body = agent_pane.update(cx, |pane, cx| {
                        pane.theme_mode = mode;
                        pane.active_tab = tab;
                        pane.set_registry(registry.clone());
                        pane.render_body_for_palette(palette, window, cx)
                    });
                    let (outer, children) =
                        measure_element_children(window, cx, center_w, win_h, body);
                    let label = format!(
                        "agent_config[{vp_name}][{theme_name}][{reg_tag}][{:?}]",
                        tab
                    );
                    verify_bounds_no_clipping(&label, center_w, outer, &children, &mut failures);
                    measured_count += 1;
                }
            }

            for tab in [
                ChannelsOpsTab::Pairings,
                ChannelsOpsTab::Tickets,
                ChannelsOpsTab::Inbound,
            ] {
                let body = ops_view.update(cx, |view, cx| {
                    view.theme_mode = mode;
                    view.active_tab = tab;
                    div()
                        .w_full()
                        .px(px(24.0))
                        .py(px(22.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(view.render_tab_contents(palette, window, cx))
                });
                let (outer, children) = measure_element_children(window, cx, center_w, win_h, body);
                let label = format!("channels_ops[{vp_name}][{theme_name}][{:?}]", tab);
                verify_bounds_no_clipping(&label, center_w, outer, &children, &mut failures);
                measured_count += 1;
            }

            for (notice_tag, notice_view) in [
                ("tickets-unavailable", &ops_unavailable_view),
                ("tickets-failed", &ops_failed_view),
            ] {
                let body = notice_view.update(cx, |view, cx| {
                    view.theme_mode = mode;
                    view.active_tab = ChannelsOpsTab::Tickets;
                    div()
                        .w_full()
                        .px(px(space::S6U))
                        .py(px(space::legacy::PX22))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(view.render_tab_contents(palette, window, cx))
                });
                let (outer, children) = measure_element_children(window, cx, center_w, win_h, body);
                let label = format!("channels_ops[{vp_name}][{theme_name}][{notice_tag}]");
                verify_bounds_no_clipping(&label, center_w, outer, &children, &mut failures);
                measured_count += 1;
            }

            for tab in ConnectionsTab::ALL {
                conn_pane.update(cx, |pane, _| {
                    pane.theme_mode = mode;
                    pane.active_tab = tab;
                });
                let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
                let cap = Rc::clone(&outer_slot);
                let mut root = div()
                    .w(px(center_w))
                    .h(px(win_h))
                    .overflow_hidden()
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(first) = children.first().copied() {
                            *cap.borrow_mut() = Some(first);
                        }
                    })
                    .child(conn_pane.clone())
                    .into_any_element();
                let available = size(
                    AvailableSpace::Definite(px(center_w)),
                    AvailableSpace::Definite(px(win_h)),
                );
                root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);
                if let Some(b) = *outer_slot.borrow() {
                    if f32::from(b.size.width) <= 0.0 || f32::from(b.right()) > center_w + 0.5 {
                        failures.push(format!(
                            "connections_pane[{vp_name}][{theme_name}][{:?}]: overflow width {}",
                            tab,
                            f32::from(b.size.width)
                        ));
                    }
                } else {
                    failures.push(format!(
                        "connections_pane[{vp_name}][{theme_name}][{:?}]: missing bounds",
                        tab
                    ));
                }
                measured_count += 1;
            }
        }
    }

    let ops_entity = conn_pane.read(cx).ops_view.clone();
    conn_pane.update(cx, |pane, cx| {
        pane.set_runtime_safety(desk_protocol::HostMode::Normal, true, cx);
    });
    let open_resp = UnifiedConnectorsResponse {
        connectors: Vec::new(),
        gate: ConnectorGateState {
            blocked: false,
            code: None,
            host_mode: "normal".to_string(),
            estop: false,
        },
        mcp_connectors: Vec::new(),
        oauth_configured_providers: Vec::new(),
    };
    ops_entity.update(cx, |ops, cx| {
        ops.emit_connectors_changed_for_test(open_resp, cx);
        if !ops.connector_gate_blocked_for_test() {
            failures.push("ops_view lost runtime estop block on open server gate".to_string());
        }
    });
    if conn_pane.read(cx).gate.blocked {
        failures.push(
            "on_connectors_changed latched runtime block into ConnectionsPane.gate.blocked"
                .to_string(),
        );
    }
    conn_pane.update(cx, |pane, cx| {
        pane.set_runtime_safety(desk_protocol::HostMode::Normal, false, cx);
    });
    if conn_pane.read(cx).gate.blocked {
        failures.push("ConnectionsPane.gate.blocked stayed true after estop cleared".to_string());
    }
    if ops_entity.read(cx).connector_gate_blocked_for_test() {
        failures.push("ops_view stayed blocked after estop cleared".to_string());
    }
    let cfg_a = desk_protocol::DeskConfig::new("http://127.0.0.1:10001", "tok-a").unwrap();
    let cfg_b = desk_protocol::DeskConfig::new("http://127.0.0.1:10002", "tok-b").unwrap();
    ops_entity.update(cx, |ops, _| {
        ops.reset_for_config_for_test(Some(&cfg_a));
        let conn_gen_1 = ops.connection_generation_for_test();
        ops.set_telegram_toggle_busy_for_test(Some("tg-1".to_string()));
        ops.reset_for_config_for_test(Some(&cfg_a));
        if ops.connection_generation_for_test() != conn_gen_1 {
            failures.push(
                "same-config reset_for_config unexpectedly bumped connection_generation"
                    .to_string(),
            );
        }
        if !ops.telegram_toggle_busy() {
            failures.push("same-config reset_for_config cleared in-flight toggle busy".to_string());
        }
        ops.reset_for_config_for_test(Some(&cfg_b));
        if ops.connection_generation_for_test() == conn_gen_1 {
            failures.push("config change did not bump connection_generation".to_string());
        }
        if ops.telegram_toggle_busy() {
            failures.push("config change did not clear toggle busy".to_string());
        }
    });

    if failures.is_empty() {
        println!(
            "channels_agents_layout: {measured_count} measured CoreText/Taffy checks passed across 900x640, 1024x700, 1280x800 (Dark & Light)"
        );
    }
    failures
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_all_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during layout measurement");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
