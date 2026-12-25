use desk_protocol::{
    AgentConfigFileContent, AgentConfigFileDescriptor, ProviderDescriptorDto, ProviderRegistry,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::agent_config_pane::{AgentConfigPane, AgentConfigSnapshotData, AgentConfigTab};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["agent_config_pane.rs", "agent_config_pane/mcp_edit.rs"];
const LONG_ERROR_MSG: &str = "https://cli.internal.example.com/agents/config/sync/manifest.json 동기화 중 응답이 시간 초과되어 현재 CLI 설정과 병합하지 못했습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AgentConfig, SOURCES;
    "typical", Typical, typical, || sv(&["메모리 · 파일", "MCP 서버", "CLAUDE.md · 글로벌"]), None;
    "empty", Empty, empty, || sv(&["메모리 · 파일", "MCP 서버", "적용된 설정"]), None;
    "dense", Dense, dense, || sv(&["메모리 · 파일", "MCP 서버", "github-mcp"]), None;
    "blocked", Blocked, blocked, || sv(&["메모리 · 파일", "CLI 동기화 권한이 거부되었습니다."]), None;
    "long-text", LongText, long_text, || sv(&["메모리 · 파일", LONG_ERROR_MSG]), None;
    "mcp-add", Typical, mcp_add, || sv(&["MCP 서버 추가 / 수정", "Claude", "Codex", "User"]), None;
    "mcp-needs-project", Blocked, mcp_needs_project, || sv(&["Project (.mcp.json)", "이 범위를 쓰려면 위에서 프로젝트를 골라 주세요."]), None;
    "unsaved-file", Typical, unsaved_file, || sv(&["CLAUDE.md", "수정됨"]), None;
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
                files: vec![sample_file("claude", "CLAUDE.md", "claude")],
                mcp_servers: serde_json::from_value(serde_json::json!([
                    {"name": "github-mcp", "provider": "claude", "scope": "user", "transport": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"], "enabled": true},
                    {"name": "docs-mcp", "provider": "codex", "scope": "project", "transport": "http", "url": "http://127.0.0.1:4100/mcp", "enabled": true}
                ])).unwrap(),
                hooks: serde_json::from_value(serde_json::json!([
                    {"provider": "claude", "scope": "user", "event": "PreToolUse", "matcher": "Bash", "command": "af-guard", "enabled": true}
                ])).unwrap(),
                skills: serde_json::from_value(serde_json::json!([
                    {"name": "code-review", "provider": "claude", "enabled": true}
                ])).unwrap(),
                ..Default::default()
            },
            cx,
        );
    })
}

fn sample_registry() -> ProviderRegistry {
    let make = |id: &str, name: &str| ProviderDescriptorDto {
        id: id.into(),
        display_name: name.into(),
        ..Default::default()
    };
    ProviderRegistry::new(vec![
        make("claude", "Claude"),
        make("codex", "Codex"),
        make("agy", "Antigravity"),
    ])
}

fn mcp_add(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, _| {
        p.set_registry(sample_registry());
        p.active_tab = AgentConfigTab::Mcp;
        p.mcp_form_open = true;
    })
}

fn mcp_needs_project(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        p.set_registry(sample_registry());
        p.active_tab = AgentConfigTab::Mcp;
        p.mcp_form_open = true;
        p.choose_mcp_place("claude", "project", cx);
    })
}

fn unsaved_file(fx: &mut FixtureCx) -> GalleryView {
    pane_view(fx, |p, cx| {
        let file = |path: &str| AgentConfigFileContent {
            root: "claude".into(),
            path: path.into(),
            exists: true,
            content: "# Project Rules".into(),
            sha256: "abc123".into(),
            ..Default::default()
        };
        let files = vec![
            sample_file("claude", "CLAUDE.md", "claude"),
            AgentConfigFileDescriptor {
                role: None,
                ..sample_file("claude", "rules/coding.md", "claude")
            },
        ];
        for path in ["CLAUDE.md", "rules/coding.md"] {
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: files.clone(),
                    loaded_file: Some(file(path)),
                    ..Default::default()
                },
                cx,
            );
            if path == "CLAUDE.md" {
                p.file_draft.replace_text_in_range(None, "저장하지 않은 글");
                p.close_file();
            }
        }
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
