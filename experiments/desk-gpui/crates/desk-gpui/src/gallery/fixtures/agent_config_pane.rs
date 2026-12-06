use desk_protocol::{
    AgentConfigFileContent, AgentConfigFileDescriptor, AgentHookItem, AgentMcpServerItem,
    AgentSkillItem,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::agent_config_pane::{AgentConfigPane, AgentConfigSnapshotData, AgentConfigTab};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["agent_config_pane.rs"];
const LONG_ERROR_MSG: &str = "https://cli.internal.example.com/agents/config/sync/manifest.json 동기화 중 응답이 시간 초과되어 현재 CLI 설정과 병합하지 못했습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AgentConfig, SOURCES;
    "typical", Typical, typical, || sv(&["메모리 · 파일", "MCP 서버", "CLAUDE.md · 글로벌"]), None;
    "empty", Empty, empty, || sv(&["메모리 · 파일", "MCP 서버", "적용된 설정"]), None;
    "dense", Dense, dense, || sv(&["메모리 · 파일", "MCP 서버", "github-mcp"]), None;
    "blocked", Blocked, blocked, || sv(&["메모리 · 파일", "CLI 동기화 권한이 거부되었습니다."]), None;
    "long-text", LongText, long_text, || sv(&["메모리 · 파일", LONG_ERROR_MSG]), None;
);

fn sample_file(root: &str, path: &str, provider: &str) -> AgentConfigFileDescriptor {
    AgentConfigFileDescriptor {
        root: root.into(),
        path: path.into(),
        exists: true,
        role: Some("primary".into()),
        provider: Some(provider.into()),
        scope: Some("user".into()),
        ..Default::default()
    }
}

fn pane_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut AgentConfigPane, &mut gpui::Context<AgentConfigPane>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = AgentConfigPane::new(cx);
        pane.theme_mode = theme;
        configure(&mut pane, cx);
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        p.set_snapshot_data(
            AgentConfigSnapshotData {
                files: vec![sample_file("claude", "CLAUDE.md", "claude")],
                loaded_file: Some(AgentConfigFileContent {
                    root: "claude".into(),
                    path: "CLAUDE.md".into(),
                    exists: true,
                    is_default: true,
                    content: "# Project Rules\n- Run tests before commit.".into(),
                    sha256: "abc123".into(),
                }),
                ..Default::default()
            },
            cx,
        );
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        p.active_tab = AgentConfigTab::Skills;
        p.set_snapshot_data(AgentConfigSnapshotData::default(), cx);
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        p.active_tab = AgentConfigTab::Mcp;
        p.set_snapshot_data(
            AgentConfigSnapshotData {
                files: vec![sample_file("~/.claude", "CLAUDE.md", "claude")],
                mcp_servers: vec![
                    AgentMcpServerItem {
                        name: "github-mcp".into(),
                        provider: "claude".into(),
                        scope: "user".into(),
                        transport: "stdio".into(),
                        command: "npx".into(),
                        args: vec!["-y".into(), "@modelcontextprotocol/server-github".into()],
                        enabled: true,
                        ..Default::default()
                    },
                    AgentMcpServerItem {
                        name: "docs-mcp".into(),
                        provider: "codex".into(),
                        scope: "project".into(),
                        transport: "http".into(),
                        url: "http://127.0.0.1:4100/mcp".into(),
                        enabled: true,
                        ..Default::default()
                    },
                ],
                hooks: vec![AgentHookItem {
                    provider: "claude".into(),
                    scope: "user".into(),
                    event: "PreToolUse".into(),
                    matcher: Some("Bash".into()),
                    command: Some("af-guard".into()),
                    enabled: Some(true),
                    ..Default::default()
                }],
                skills: vec![AgentSkillItem {
                    name: "code-review".into(),
                    provider: "claude".into(),
                    enabled: Some(true),
                    ..Default::default()
                }],
                ..Default::default()
            },
            cx,
        );
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        p.active_tab = AgentConfigTab::Hooks;
        p.apply_cli_sync_result(None, Err("CLI 동기화 권한이 거부되었습니다.".into()), cx);
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        p.active_tab = AgentConfigTab::Files;
        p.apply_cli_sync_result(None, Err(LONG_ERROR_MSG.into()), cx);
    })
}
