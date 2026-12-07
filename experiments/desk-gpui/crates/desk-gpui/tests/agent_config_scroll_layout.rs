#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/agent_config_pane.rs"]
mod agent_config_pane;
#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use desk_protocol::{
    AgentConfigDiffResponse, AgentConfigFileContent, AgentConfigFileDescriptor, AgentHookItem,
    AgentMcpServerItem, AgentSkillItem, LoadedSessionAgentConfig,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AvailableSpace, Bounds, Context, Entity,
    EntityInputHandler, IntoElement, Keystroke, Modifiers, ParentElement, Pixels, Render,
    ScrollDelta, ScrollWheelEvent, Styled, TouchPhase, Window, WindowBounds, WindowOptions, canvas,
    div, point, prelude::*, px, size,
};

use crate::agent_config_pane::{
    AgentConfigLayoutProbe, AgentConfigPane, AgentConfigProjectRef, AgentConfigSessionRef,
    AgentConfigSnapshotData, AgentConfigTab, format_session_pill_labels, parse_loaded_mcp_entries,
};
use crate::theme::{MONO_FONT_FAMILY, ThemeMode, ThemePalette};

const VIEWPORTS: [(&str, f32, f32); 2] = [("narrow", 650.0, 640.0), ("wide", 1030.0, 800.0)];

fn make_lines(count: usize, with_long_line_16: bool) -> String {
    if count == 0 {
        return String::new();
    }
    let mut lines = Vec::with_capacity(count);
    for idx in 1..=count {
        if with_long_line_16 && idx == 16 {
            lines.push(
                "16번 줄 매우 긴 규칙 설명: 한국어와 영문 식별자 agent_config_scroll_layout_long_token_without_wrap_limit_0123456789_abcdefghijklmnopqrstuvwxyz_ABCDEFGHIJKLMNOPQRSTUVWXYZ_추가검증문구"
                    .to_string(),
            );
        } else {
            lines.push(format!(
                "{idx:03}: 에이전트 구성 규칙 라인 {idx} — 한글과 ASCII 혼합 텍스트"
            ));
        }
    }
    lines.join("\n")
}

fn sample_files() -> Vec<AgentConfigFileDescriptor> {
    vec![
        AgentConfigFileDescriptor {
            root: "agentflow".to_string(),
            path: "INSTRUCTIONS.md".to_string(),
            exists: true,
            role: Some("primary".to_string()),
            provider: Some("all".to_string()),
            scope: Some("project".to_string()),
            kind: Some("instructions".to_string()),
            name: Some("INSTRUCTIONS.md".to_string()),
            absolute_path: Some("/workspace/agentflow-desk/.agent-flow/INSTRUCTIONS.md".to_string()),
            ..Default::default()
        },
        AgentConfigFileDescriptor {
            root: "claude".to_string(),
            path: "CLAUDE.md".to_string(),
            exists: true,
            role: Some("legacy".to_string()),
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
            role: Some("legacy".to_string()),
            provider: Some("codex".to_string()),
            scope: Some("user".to_string()),
            kind: Some("memory".to_string()),
            name: Some("AGENTS.md".to_string()),
            ..Default::default()
        },
        AgentConfigFileDescriptor {
            root: "project".to_string(),
            path: "rules/korean_layout_guidelines_extremely_long_unspaced_file_name_for_wrap_verification_0123456789.md".to_string(),
            exists: false,
            role: None,
            provider: Some("claude".to_string()),
            scope: Some("project".to_string()),
            kind: Some("rule".to_string()),
            name: Some("korean-layout-guidelines.md".to_string()),
            ..Default::default()
        },
    ]
}

fn sample_mcp_servers() -> Vec<AgentMcpServerItem> {
    (0..8)
        .map(|ix| AgentMcpServerItem {
            name: if ix == 0 {
                "mcp-server-unspaced-long-identifier-0123456789-abcdefghijklmnopqrstuvwxyz"
                    .to_string()
            } else {
                format!("mcp-server-{ix}")
            },
            provider: if ix % 2 == 0 { "claude" } else { "codex" }.to_string(),
            scope: "project".to_string(),
            transport: if ix % 2 == 0 { "stdio" } else { "http" }.to_string(),
            command: if ix % 2 == 0 {
                "npx".to_string()
            } else {
                String::new()
            },
            args: if ix % 2 == 0 {
                vec![
                    "-y".to_string(),
                    "@modelcontextprotocol/server-filesystem".to_string(),
                    format!("/Users/operator/workspace/project-{ix}"),
                ]
            } else {
                Vec::new()
            },
            url: if ix % 2 == 1 {
                format!("https://mcp.localhost/v1/server-{ix}/sse")
            } else {
                String::new()
            },
            enabled: ix % 3 != 0,
            file: ".mcp.json".to_string(),
            raw: serde_json::json!({}),
        })
        .collect()
}

fn sample_hooks() -> Vec<AgentHookItem> {
    (0..10)
        .map(|ix| AgentHookItem {
            provider: "claude".to_string(),
            scope: "project".to_string(),
            event: if ix == 0 {
                "PreToolUse_extremely_long_unspaced_hook_event_identifier_0123456789_verification"
                    .to_string()
            } else {
                format!("PreToolUse_{ix}")
            },
            matcher: Some(
                "Bash|Edit|Write|NotebookEdit|WebFetch|CustomUnspacedToolMatcherToken".to_string(),
            ),
            command: Some(format!(
                "sh tools/check-safe-cmd.sh --step={ix} --strict-mode --long-arg=0123456789abcdef"
            )),
            handler: None,
            file: Some(".claude/settings.json".to_string()),
            enabled: Some(ix % 2 == 0),
        })
        .collect()
}

fn sample_skills() -> Vec<AgentSkillItem> {
    (0..10)
        .map(|ix| AgentSkillItem {
            name: if ix == 0 {
                "korean-skill-audit-extremely-long-unspaced-skill-name-0123456789-abcdefghijklmnopqrstuvwxyz".to_string()
            } else {
                format!("korean-skill-audit-{ix}")
            },
            provider: if ix % 2 == 0 { "claude" } else { "codex" }.to_string(),
            enabled: Some(ix % 3 != 0),
            visibility: Some("켜짐".to_string()),
            path: Some(format!(
                "skills/korean-skill-audit-{ix}/very_long_nested_directory_name_0123456789/SKILL.md"
            )),
        })
        .collect()
}

fn sample_loaded_empty() -> LoadedSessionAgentConfig {
    LoadedSessionAgentConfig {
        session_id: "sess-1111aaaa".to_string(),
        provider: "codex".to_string(),
        mcp_servers: serde_json::json!([]),
        files: Vec::new(),
        hooks: Vec::new(),
        skills: Vec::new(),
    }
}

fn sample_loaded_populated() -> LoadedSessionAgentConfig {
    LoadedSessionAgentConfig {
        session_id: "sess-2222bbbb".to_string(),
        provider: "claude".to_string(),
        mcp_servers: serde_json::json!([
            {
                "name": "filesystem-extremely-long-unspaced-mcp-entry-0123456789-abcdefghijklmnopqrstuvwxyz",
                "transport": "stdio",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/workspace/very_long_path_0123456789"],
                "enabled": true
            },
            {
                "name": "docs-http",
                "type": "http",
                "url": "https://mcp.localhost/docs/sse",
                "enabled": false
            }
        ]),
        files: vec![
            serde_json::json!({
                "root": "agentflow",
                "path": "INSTRUCTIONS.md",
                "role": "primary",
                "scope": "project",
                "provider": "all",
                "exists": true,
                "absolutePath": "/workspace/agentflow-desk/.agent-flow/INSTRUCTIONS.md"
            }),
            serde_json::json!({
                "root": "claude",
                "path": ".claude/rules/korean_ui_guidelines_very_long_unspaced_file_identifier_0123456789.md",
                "role": "legacy",
                "scope": "project",
                "provider": "claude",
                "exists": true
            }),
        ],
        hooks: vec![
            serde_json::json!({
                "event": "PreToolUse_long_unspaced_hook_identifier_0123456789",
                "matcher": "Bash|Edit|Write",
                "provider": "claude",
                "scope": "project",
                "command": "sh tools/lint-diff.sh --staged",
                "enabled": true
            }),
        ],
        skills: vec![
            serde_json::json!({
                "name": "write-for-work-extremely-long-unspaced-skill-name-0123456789",
                "provider": "agentflow",
                "visibility": "켜짐",
                "scope": "project",
                "path": "skills/write-for-work/SKILL.md",
                "enabled": true
            }),
        ],
    }
}

fn measure_pane_entity(
    window: &mut Window,
    cx: &mut App,
    pane: &Entity<AgentConfigPane>,
    pane_w: f32,
    pane_h: f32,
) -> Bounds<Pixels> {
    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let outer_cap = Rc::clone(&outer_slot);

    let mut root = div()
        .w(px(pane_w))
        .h(px(pane_h))
        .overflow_hidden()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *outer_cap.borrow_mut() = Some(first);
            }
        })
        .child(pane.clone())
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(pane_w)),
        AvailableSpace::Definite(px(pane_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    outer_slot
        .borrow()
        .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))))
}

type MeasuredBodyResult = (
    Bounds<Pixels>,
    Vec<Bounds<Pixels>>,
    Vec<(String, Bounds<Pixels>)>,
);

fn measure_body_children(
    window: &mut Window,
    cx: &mut App,
    pane: &Entity<AgentConfigPane>,
    palette: &'static ThemePalette,
    pane_w: f32,
    pane_h: f32,
) -> MeasuredBodyResult {
    let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let children_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let probe: AgentConfigLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    let outer_cap = Rc::clone(&outer_slot);
    let children_cap = Rc::clone(&children_slot);

    let body = pane.update(cx, |p, cx| {
        p.layout_probe = Some(Rc::clone(&probe));
        p.render_body_for_palette(palette, window, cx)
    });
    let measured = body.on_children_prepainted(move |children, _, _| {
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

    pane.update(cx, |p, _| {
        p.layout_probe = None;
    });
    let outer = outer_slot
        .borrow()
        .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))));
    let children = children_slot.borrow().clone();
    let probed = probe.borrow().clone();
    (outer, children, probed)
}

fn check_body_geometry(
    label: &str,
    pane_w: f32,
    outer: Bounds<Pixels>,
    children: &[Bounds<Pixels>],
    probed: &[(String, Bounds<Pixels>)],
    required_tags: &[&str],
    failures: &mut Vec<String>,
) {
    let ow = f32::from(outer.size.width);
    let oh = f32::from(outer.size.height);
    if ow <= 0.0 || oh <= 0.0 {
        failures.push(format!("{label}: zero outer dimensions {ow}x{oh}"));
        return;
    }
    if f32::from(outer.right()) > pane_w + 0.5 || f32::from(outer.left()) < -0.5 {
        failures.push(format!(
            "{label}: outer horizontal overflow [{:.1}, {:.1}] > {pane_w:.1}",
            f32::from(outer.left()),
            f32::from(outer.right())
        ));
    }
    let (Some(first), Some(last)) = (children.first(), children.last()) else {
        failures.push(format!("{label}: missing body children"));
        return;
    };
    let top_pad = f32::from(first.top()) - f32::from(outer.top());
    let bottom_pad = f32::from(outer.bottom()) - f32::from(last.bottom());
    if (top_pad - bottom_pad).abs() > 1.5 {
        failures.push(format!(
            "{label}: asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1}"
        ));
    }
    for (idx, child) in children.iter().enumerate() {
        let cw = f32::from(child.size.width);
        let ch = f32::from(child.size.height);
        if cw <= 0.0 || ch <= 0.0 {
            failures.push(format!("{label} child[{idx}]: zero size {cw:.1}x{ch:.1}"));
        }
        if cw < 28.0 && ch > 44.0 {
            failures.push(format!(
                "{label} child[{idx}]: vertical crush detected ({cw:.1}x{ch:.1})"
            ));
        }
        if f32::from(child.right()) > pane_w + 0.5 || f32::from(child.left()) < -0.5 {
            failures.push(format!(
                "{label} child[{idx}]: horizontal overflow [{:.1}, {:.1}] > {pane_w:.1}",
                f32::from(child.left()),
                f32::from(child.right())
            ));
        }
    }
    let max_right = f32::from(outer.right()).min(pane_w);
    let min_left = f32::from(outer.left());
    for (tag, child) in probed {
        let cw = f32::from(child.size.width);
        let ch = f32::from(child.size.height);
        if cw <= 0.0 || ch <= 0.0 {
            failures.push(format!("{label} {tag}: zero size {cw:.1}x{ch:.1}"));
        }
        if cw < 28.0 && ch > 44.0 {
            failures.push(format!(
                "{label} {tag}: vertical crush detected ({cw:.1}x{ch:.1})"
            ));
        }
        if f32::from(child.left()) < min_left - 0.5 || f32::from(child.right()) > max_right + 0.5 {
            failures.push(format!(
                "{label} {tag}: horizontal overflow [{:.1}, {:.1}] outside [{min_left:.1}, {max_right:.1}]",
                f32::from(child.left()),
                f32::from(child.right())
            ));
        }
    }
    for req in required_tags {
        if !probed.iter().any(|(tag, _)| tag.starts_with(req)) {
            failures.push(format!("{label}: missing required probe tag '{req}'"));
        }
    }
}

fn keystroke(key: &str) -> Keystroke {
    Keystroke {
        modifiers: Modifiers::default(),
        key: key.to_string(),
        key_char: None,
    }
}

fn wheel_event(position: gpui::Point<Pixels>, delta_x: f32, delta_y: f32) -> ScrollWheelEvent {
    ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(delta_x), px(delta_y))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    }
}

struct ProbeRoot {
    pane: Entity<AgentConfigPane>,
    width: f32,
    height: f32,
    matrix_failures: Option<Rc<RefCell<Vec<String>>>>,
}

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.clone();
        let matrix_failures = self.matrix_failures.take();
        div()
            .w(px(self.width))
            .h(px(self.height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.pane.clone())
            .when_some(matrix_failures, |root, failures_slot| {
                root.child(
                    canvas(
                        move |_, window, cx| {
                            let mut failures = failures_slot.borrow_mut();
                            verify_audit_matrix(window, cx, &pane, &mut failures);
                        },
                        |_, _, _, _| {},
                    )
                    .size_0(),
                )
            })
    }
}

fn verify_audit_matrix(
    window: &mut Window,
    cx: &mut App,
    pane: &Entity<AgentConfigPane>,
    failures: &mut Vec<String>,
) {
    for &(vp_name, pane_w, pane_h) in &VIEWPORTS {
        for (theme_name, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            let palette = ThemePalette::for_mode(mode);
            for lines in [0usize, 5, 22, 60, 120] {
                let content = make_lines(lines, lines >= 22);
                pane.update(cx, |p, cx| {
                    p.theme_mode = mode;
                    p.active_tab = AgentConfigTab::Files;
                    p.set_snapshot_data(
                        AgentConfigSnapshotData {
                            files: sample_files(),
                            loaded_file: Some(AgentConfigFileContent {
                                root: "claude".to_string(),
                                path: format!("CLAUDE-{lines}.md"),
                                exists: true,
                                content: content.clone(),
                                sha256: "abc12345".to_string(),
                                ..Default::default()
                            }),
                            mcp_servers: sample_mcp_servers(),
                            hooks: sample_hooks(),
                            skills: sample_skills(),
                            loaded_session: Some(sample_loaded_populated()),
                        },
                        cx,
                    );
                });

                let _ = measure_pane_entity(window, cx, pane, pane_w, pane_h);
                let (vp_bounds, max_off, content_sz, ed_bounds) = pane.read_with(cx, |p, _| {
                    (
                        p.editor_scroll.bounds(),
                        p.editor_scroll.max_offset(),
                        p.editor_content_size,
                        p.editor_bounds.unwrap_or_default(),
                    )
                });
                let expected_vp_h = (lines.max(1) as f32 * 19.0 + 20.0).clamp(240.0, 420.0);
                let expected_content_h = (lines.max(1) as f32 * 19.0 + 20.0).max(expected_vp_h);

                if (f32::from(vp_bounds.size.height) - expected_vp_h).abs() > 1.5 {
                    failures.push(format!(
                        "editor_vp[{vp_name}][{theme_name}][lines={lines}]: height {:.1} != {expected_vp_h:.1}",
                        f32::from(vp_bounds.size.height)
                    ));
                }
                if (f32::from(content_sz.height) - expected_content_h).abs() > 1.5 {
                    failures.push(format!(
                        "editor_content[{vp_name}][{theme_name}][lines={lines}]: height {:.1} != {expected_content_h:.1}",
                        f32::from(content_sz.height)
                    ));
                }

                if lines <= 5 {
                    if f32::from(max_off.height) > 0.5 {
                        failures.push(format!(
                            "editor[{vp_name}][{theme_name}][lines={lines}]: unexpected vertical max_offset={:.1}",
                            f32::from(max_off.height)
                        ));
                    }
                } else {
                    if f32::from(max_off.height) <= 0.0 || f32::from(max_off.width) <= 0.0 {
                        failures.push(format!(
                            "editor[{vp_name}][{theme_name}][lines={lines}]: expected positive max_offset, got ({:.1}, {:.1})",
                            f32::from(max_off.width),
                            f32::from(max_off.height)
                        ));
                    }
                    pane.read_with(cx, |p, _| {
                        p.editor_scroll
                            .set_offset(point(-max_off.width, -max_off.height));
                    });
                    let _ = measure_pane_entity(window, cx, pane, pane_w, pane_h);
                    let (scrolled_vp, scrolled_ed, off_after) = pane.read_with(cx, |p, _| {
                        (
                            p.editor_scroll.bounds(),
                            p.editor_bounds.unwrap_or_default(),
                            p.editor_scroll.offset(),
                        )
                    });
                    let last_line_bottom =
                        f32::from(scrolled_ed.top()) + 10.0 + lines as f32 * 19.0;
                    if last_line_bottom > f32::from(scrolled_vp.bottom()) + 1.5 {
                        failures.push(format!(
                            "editor[{vp_name}][{theme_name}][lines={lines}]: bottom line unreachable ({last_line_bottom:.1} > vp_b {:.1}, off_y={:.1})",
                            f32::from(scrolled_vp.bottom()),
                            f32::from(off_after.y)
                        ));
                    }
                    if f32::from(scrolled_ed.right()) > f32::from(scrolled_vp.right()) + 1.5 {
                        failures.push(format!(
                            "editor[{vp_name}][{theme_name}][lines={lines}]: right end unreachable ({:.1} > vp_r {:.1})",
                            f32::from(scrolled_ed.right()),
                            f32::from(scrolled_vp.right())
                        ));
                    }
                    pane.read_with(cx, |p, _| {
                        p.editor_scroll.set_offset(point(px(0.0), px(0.0)));
                    });
                }

                if theme_name == "dark" {
                    println!(
                        "AFTER lines={lines:3} pane={pane_w:.0}x{pane_h:.0} vp={:.1}x{:.1} content={:.1}x{:.1} max_off=({:.1},{:.1}) ed_bounds={:.1}x{:.1}",
                        f32::from(vp_bounds.size.width),
                        f32::from(vp_bounds.size.height),
                        f32::from(content_sz.width),
                        f32::from(content_sz.height),
                        f32::from(max_off.width),
                        f32::from(max_off.height),
                        f32::from(ed_bounds.size.width),
                        f32::from(ed_bounds.size.height),
                    );
                }
            }

            for tab in AgentConfigTab::ALL {
                pane.update(cx, |p, cx| {
                    p.theme_mode = mode;
                    p.active_tab = tab;
                    if tab == AgentConfigTab::Loaded {
                        p.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: sample_files(),
                                mcp_servers: sample_mcp_servers(),
                                hooks: sample_hooks(),
                                skills: sample_skills(),
                                loaded_session: Some(sample_loaded_empty()),
                                ..Default::default()
                            },
                            cx,
                        );
                    }
                });
                let (outer, children, probed) =
                    measure_body_children(window, cx, pane, palette, pane_w, pane_h);
                let req_tags: &[&str] = match tab {
                    AgentConfigTab::Files => &[
                        "body-header",
                        "files-response-style-bar",
                        "files-list-hdr",
                        "files-row-hdr",
                        "files-legacy-hdr",
                        "files-legacy-actions",
                        "files-toolbar",
                        "files-split",
                    ],
                    AgentConfigTab::Mcp => &["body-header", "mcp-hdr", "mcp-card", "mcp-card-hdr"],
                    AgentConfigTab::Loaded => &["body-header", "loaded-pills", "small-input"],
                    AgentConfigTab::Hooks => &["body-header", "hooks-card", "hooks-card-hdr"],
                    AgentConfigTab::Skills => &[
                        "body-header",
                        "skills-card",
                        "skills-card-hdr",
                        "skills-legend",
                    ],
                };
                check_body_geometry(
                    &format!("tab[{vp_name}][{theme_name}][{tab:?}]"),
                    pane_w,
                    outer,
                    &children,
                    &probed,
                    req_tags,
                    failures,
                );
                if theme_name == "dark" {
                    let max_probe_r = probed
                        .iter()
                        .map(|(_, b)| f32::from(b.right()))
                        .fold(0.0f32, f32::max);
                    println!(
                        "PROBE tab={tab:?} pane={pane_w:.0}x{pane_h:.0} count={} max_right={max_probe_r:.1}/{pane_w:.0}",
                        probed.len()
                    );
                }

                if tab == AgentConfigTab::Files {
                    pane.update(cx, |p, cx| {
                        p.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: sample_files(),
                                loaded_file: Some(AgentConfigFileContent {
                                    root: "agentflow".to_string(),
                                    path: "INSTRUCTIONS.md".to_string(),
                                    exists: true,
                                    content: make_lines(12, false),
                                    sha256: "prim1".to_string(),
                                    ..Default::default()
                                }),
                                mcp_servers: sample_mcp_servers(),
                                hooks: sample_hooks(),
                                skills: sample_skills(),
                                loaded_session: Some(sample_loaded_populated()),
                            },
                            cx,
                        );
                        p.apply_cli_sync_result(
                            None,
                            Ok(desk_protocol::AgentConfigSyncCliResponse {
                                ok: true,
                                outcomes: vec![
                                    desk_protocol::CliSyncTargetOutcome {
                                        root: "claude".to_string(),
                                        path: "CLAUDE.md".to_string(),
                                        status: "synced".to_string(),
                                        reason: None,
                                        backup_path: Some("/tmp/.claude/CLAUDE.md.bak-123".to_string()),
                                    },
                                    desk_protocol::CliSyncTargetOutcome {
                                        root: "codex".to_string(),
                                        path: "AGENTS.md".to_string(),
                                        status: "skipped".to_string(),
                                        reason: Some("미설치".to_string()),
                                        backup_path: None,
                                    },
                                ],
                            }),
                            cx,
                        );
                    });
                    let (sync_outer, sync_children, sync_probed) =
                        measure_body_children(window, cx, pane, palette, pane_w, pane_h);
                    check_body_geometry(
                        &format!("tab[{vp_name}][{theme_name}][FilesPrimarySyncBanner]"),
                        pane_w,
                        sync_outer,
                        &sync_children,
                        &sync_probed,
                        &[
                            "body-header",
                            "status-banner",
                            "files-list-hdr",
                            "files-legacy-hdr",
                            "files-legacy-actions",
                            "files-toolbar",
                            "files-split",
                        ],
                        failures,
                    );
                    if theme_name == "dark" {
                        let max_probe_r = sync_probed
                            .iter()
                            .map(|(_, b)| f32::from(b.right()))
                            .fold(0.0f32, f32::max);
                        println!(
                            "PROBE tab=FilesPrimarySyncBanner pane={pane_w:.0}x{pane_h:.0} count={} max_right={max_probe_r:.1}/{pane_w:.0}",
                            sync_probed.len()
                        );
                    }
                    pane.update(cx, |p, cx| {
                        p.apply_cli_sync_result(
                            None,
                            Ok(desk_protocol::AgentConfigSyncCliResponse {
                                ok: true,
                                outcomes: vec![],
                            }),
                            cx,
                        );
                        let mut default_files = sample_files();
                        if let Some(first) = default_files.first_mut() {
                            first.exists = false;
                            first.is_default = Some(true);
                        }
                        p.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: default_files,
                                loaded_file: Some(AgentConfigFileContent {
                                    root: "agentflow".to_string(),
                                    path: "INSTRUCTIONS.md".to_string(),
                                    exists: false,
                                    is_default: true,
                                    content: make_lines(18, false),
                                    sha256: "default18".to_string(),
                                }),
                                mcp_servers: sample_mcp_servers(),
                                hooks: sample_hooks(),
                                skills: sample_skills(),
                                loaded_session: Some(sample_loaded_populated()),
                            },
                            cx,
                        );
                    });
                    let (def_outer, def_children, def_probed) =
                        measure_body_children(window, cx, pane, palette, pane_w, pane_h);
                    check_body_geometry(
                        &format!("tab[{vp_name}][{theme_name}][FilesDefaultBuiltIn]"),
                        pane_w,
                        def_outer,
                        &def_children,
                        &def_probed,
                        &[
                            "body-header",
                            "status-banner",
                            "files-list-hdr",
                            "files-row-hdr",
                            "files-legacy-hdr",
                            "files-legacy-actions",
                            "files-toolbar",
                            "files-split",
                        ],
                        failures,
                    );
                    if theme_name == "dark" {
                        let max_probe_r = def_probed
                            .iter()
                            .map(|(_, b)| f32::from(b.right()))
                            .fold(0.0f32, f32::max);
                        println!(
                            "PROBE tab=FilesDefaultBuiltIn pane={pane_w:.0}x{pane_h:.0} count={} max_right={max_probe_r:.1}/{pane_w:.0}",
                            def_probed.len()
                        );
                    }
                    pane.update(cx, |p, cx| {
                        let mut empty_files = sample_files();
                        if let Some(first) = empty_files.first_mut() {
                            first.exists = false;
                            first.is_default = Some(false);
                        }
                        p.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: empty_files,
                                loaded_file: Some(AgentConfigFileContent {
                                    root: "agentflow".to_string(),
                                    path: "INSTRUCTIONS.md".to_string(),
                                    exists: false,
                                    is_default: false,
                                    content: String::new(),
                                    sha256: String::new(),
                                }),
                                mcp_servers: sample_mcp_servers(),
                                hooks: sample_hooks(),
                                skills: sample_skills(),
                                loaded_session: Some(sample_loaded_populated()),
                            },
                            cx,
                        );
                    });
                    let (empty_outer, empty_children, empty_probed) =
                        measure_body_children(window, cx, pane, palette, pane_w, pane_h);
                    check_body_geometry(
                        &format!("tab[{vp_name}][{theme_name}][FilesEmptyPrimary]"),
                        pane_w,
                        empty_outer,
                        &empty_children,
                        &empty_probed,
                        &[
                            "body-header",
                            "files-response-style-bar",
                            "files-empty-instructions-hint",
                            "files-list-hdr",
                            "files-row-hdr",
                            "files-toolbar",
                            "files-split",
                        ],
                        failures,
                    );
                    pane.update(cx, |p, cx| {
                        p.pending_cli_sync_confirm = true;
                        cx.notify();
                    });
                    let (cfm_outer, cfm_children, cfm_probed) =
                        measure_body_children(window, cx, pane, palette, pane_w, pane_h);
                    check_body_geometry(
                        &format!("tab[{vp_name}][{theme_name}][FilesSyncConfirm]"),
                        pane_w,
                        cfm_outer,
                        &cfm_children,
                        &cfm_probed,
                        &[
                            "body-header",
                            "cli-sync-confirm-banner",
                            "status-banner",
                            "files-list-hdr",
                            "files-toolbar",
                            "files-split",
                        ],
                        failures,
                    );
                    if theme_name == "dark" {
                        let max_probe_r = cfm_probed
                            .iter()
                            .map(|(_, b)| f32::from(b.right()))
                            .fold(0.0f32, f32::max);
                        println!(
                            "PROBE tab=FilesSyncConfirm pane={pane_w:.0}x{pane_h:.0} count={} max_right={max_probe_r:.1}/{pane_w:.0}",
                            cfm_probed.len()
                        );
                    }
                    pane.update(cx, |p, cx| {
                        p.pending_cli_sync_confirm = false;
                        cx.notify();
                    });
                }

                if tab == AgentConfigTab::Loaded {
                    pane.update(cx, |p, cx| {
                        p.set_snapshot_data(
                            AgentConfigSnapshotData {
                                files: sample_files(),
                                mcp_servers: sample_mcp_servers(),
                                hooks: sample_hooks(),
                                skills: sample_skills(),
                                loaded_session: Some(sample_loaded_populated()),
                                ..Default::default()
                            },
                            cx,
                        );
                    });
                    let (pop_outer, pop_children, pop_probed) =
                        measure_body_children(window, cx, pane, palette, pane_w, pane_h);
                    check_body_geometry(
                        &format!("tab[{vp_name}][{theme_name}][LoadedPopulated]"),
                        pane_w,
                        pop_outer,
                        &pop_children,
                        &pop_probed,
                        &[
                            "body-header",
                            "loaded-pills",
                            "loaded-summary-hdr",
                            "loaded-mcp-hdr",
                            "loaded-files-hdr",
                            "loaded-hooks-hdr",
                            "loaded-skills-hdr",
                            "loaded-extra-chips",
                        ],
                        failures,
                    );
                    if theme_name == "dark" {
                        let max_probe_r = pop_probed
                            .iter()
                            .map(|(_, b)| f32::from(b.right()))
                            .fold(0.0f32, f32::max);
                        println!(
                            "PROBE tab=LoadedPopulated pane={pane_w:.0}x{pane_h:.0} count={} max_right={max_probe_r:.1}/{pane_w:.0}",
                            pop_probed.len()
                        );
                    }
                }

                let _ = measure_pane_entity(window, cx, pane, pane_w, pane_h);
                let (outer_max, outer_vp) =
                    pane.read_with(cx, |p, _| (p.scroll.max_offset(), p.scroll.bounds()));
                if f32::from(outer_max.height) > 0.0 {
                    pane.read_with(cx, |p, _| {
                        p.scroll.set_offset(point(px(0.0), -outer_max.height));
                    });
                    let _ = measure_pane_entity(window, cx, pane, pane_w, pane_h);
                    let (body_item, off_y) = pane.read_with(cx, |p, _| {
                        (p.scroll.bounds_for_item(0), f32::from(p.scroll.offset().y))
                    });
                    if let Some(item_b) = body_item {
                        let scrolled_b = f32::from(item_b.bottom()) + off_y;
                        if scrolled_b > f32::from(outer_vp.bottom()) + 1.5 {
                            failures.push(format!(
                                "outer_scroll[{vp_name}][{theme_name}][{tab:?}]: bottom unreachable ({scrolled_b:.1} > {:.1})",
                                f32::from(outer_vp.bottom())
                            ));
                        }
                    }
                    pane.read_with(cx, |p, _| {
                        p.scroll.set_offset(point(px(0.0), px(0.0)));
                    });
                }
            }
        }
    }

    let bounds_overlap = |a: &Bounds<Pixels>, b: &Bounds<Pixels>| -> bool {
        let al = f32::from(a.left());
        let ar = f32::from(a.right());
        let at = f32::from(a.top());
        let ab = f32::from(a.bottom());
        let bl = f32::from(b.left());
        let br = f32::from(b.right());
        let bt = f32::from(b.top());
        let bb = f32::from(b.bottom());
        al < br - 0.5 && bl < ar - 0.5 && at < bb - 0.5 && bt < ab - 0.5
    };
    let five_windows = [
        (900.0_f32, 640.0_f32),
        (1024.0, 700.0),
        (1120.0, 720.0),
        (1280.0, 800.0),
        (1440.0, 900.0),
    ];
    for (win_w, win_h) in five_windows {
        let pane_w = win_w - 260.0;
        for (theme_name, mode) in [("dark", ThemeMode::Dark), ("light", ThemeMode::Light)] {
            let palette = ThemePalette::for_mode(mode);
            pane.update(cx, |p, cx| {
                p.theme_mode = mode;
                p.active_tab = AgentConfigTab::Files;
                p.set_response_style(desk_protocol::ResponseStyleSettings::default(), cx);
                let mut empty_files = sample_files();
                if let Some(first) = empty_files.first_mut() {
                    first.exists = false;
                    first.is_default = Some(false);
                }
                p.set_snapshot_data(
                    AgentConfigSnapshotData {
                        files: empty_files,
                        loaded_file: Some(AgentConfigFileContent {
                            root: "agentflow".to_string(),
                            path: "INSTRUCTIONS.md".to_string(),
                            exists: false,
                            is_default: false,
                            content: String::new(),
                            sha256: String::new(),
                        }),
                        mcp_servers: sample_mcp_servers(),
                        hooks: sample_hooks(),
                        skills: sample_skills(),
                        loaded_session: Some(sample_loaded_populated()),
                    },
                    cx,
                );
            });
            let (outer, children, probed) =
                measure_body_children(window, cx, pane, palette, pane_w, win_h);
            check_body_geometry(
                &format!("agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]"),
                pane_w,
                outer,
                &children,
                &probed,
                &[
                    "files-response-style-bar",
                    "files-empty-instructions-hint",
                    "files-row-hdr",
                    "files-toolbar-left",
                    "files-toolbar-actions",
                ],
                failures,
            );
            let bar_items: Vec<Bounds<Pixels>> = probed
                .iter()
                .filter(|(t, _)| t.starts_with("files-response-style-bar["))
                .map(|(_, b)| *b)
                .collect();
            let row0_items: Vec<Bounds<Pixels>> = probed
                .iter()
                .filter(|(t, _)| t == "files-row-hdr[0]" || t == "files-row-hdr[1]")
                .take(2)
                .map(|(_, b)| *b)
                .collect();
            let tb_left: Vec<Bounds<Pixels>> = probed
                .iter()
                .filter(|(t, _)| t.starts_with("files-toolbar-left["))
                .map(|(_, b)| *b)
                .collect();
            let hint_items: Vec<Bounds<Pixels>> = probed
                .iter()
                .filter(|(t, _)| t.starts_with("files-empty-instructions-hint["))
                .map(|(_, b)| *b)
                .collect();
            if bar_items.len() != 2 {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: expected 2 items in files-response-style-bar, got {}",
                    bar_items.len()
                ));
                continue;
            }
            let (bar_txt, bar_btn) = (bar_items[0], bar_items[1]);
            let (bt_w, bt_h) = (f32::from(bar_txt.size.width), f32::from(bar_txt.size.height));
            let (bb_w, bb_h) = (f32::from(bar_btn.size.width), f32::from(bar_btn.size.height));
            if bt_w < 200.0
                || bt_h < 14.0
                || bb_w < 54.0
                || !(16.0..=36.0).contains(&bb_h)
                || bounds_overlap(&bar_txt, &bar_btn)
            {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: bad style bar txt={bt_w:.1}x{bt_h:.1} btn={bb_w:.1}x{bb_h:.1}"
                ));
            }
            if row0_items.len() < 2
                || bounds_overlap(&row0_items[0], &row0_items[1])
                || !(12.0..=22.0).contains(&f32::from(row0_items[0].size.height))
                || !(14.0..=32.0).contains(&f32::from(row0_items[1].size.height))
            {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: bad primary row title/badge {:?}",
                    row0_items
                ));
            }
            for (i, a) in tb_left.iter().enumerate() {
                for (j, b) in tb_left.iter().enumerate().take(i) {
                    if bounds_overlap(a, b) {
                        failures.push(format!(
                            "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: files-toolbar-left[{j}] overlaps [{i}]"
                        ));
                    }
                }
            }
            let Some(tb_badge) = tb_left.last().copied() else {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: missing toolbar empty badge"
                ));
                continue;
            };
            let (tbb_w, tbb_h) = (f32::from(tb_badge.size.width), f32::from(tb_badge.size.height));
            if tbb_w < 44.0 || !(14.0..=32.0).contains(&tbb_h) {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: bad toolbar badge {tbb_w:.1}x{tbb_h:.1}"
                ));
            }
            let Some(hint_b) = hint_items.first().copied() else {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: missing empty hint"
                ));
                continue;
            };
            let (hw, hh) = (f32::from(hint_b.size.width), f32::from(hint_b.size.height));
            if hw < 200.0 || hh < 16.0 || bounds_overlap(&tb_badge, &hint_b) {
                failures.push(format!(
                    "agent_cfg_5vp[{win_w:.0}x{win_h:.0}][{theme_name}]: bad hint {hw:.1}x{hh:.1}"
                ));
            }
            println!(
                "agent_cfg_empty_layout {theme_name}@{win_w:.0}x{win_h:.0}(pane={pane_w:.0}): bar_txt={bt_w:.1}x{bt_h:.1} bar_btn={bb_w:.1}x{bb_h:.1} list_title={:.1}x{:.1} list_badge={:.1}x{:.1} tb_badge={tbb_w:.1}x{tbb_h:.1} hint={hw:.1}x{hh:.1}",
                f32::from(row0_items[0].size.width),
                f32::from(row0_items[0].size.height),
                f32::from(row0_items[1].size.width),
                f32::from(row0_items[1].size.height),
            );
        }
    }

    let dup_labels = format_session_pill_labels(&[
        AgentConfigSessionRef {
            id: "sess-1111aaaa".to_string(),
            title: "하잉".to_string(),
            provider: "codex".to_string(),
        },
        AgentConfigSessionRef {
            id: "sess-2222bbbb".to_string(),
            title: "하잉".to_string(),
            provider: "codex".to_string(),
        },
    ]);
    if dup_labels.len() != 2 || dup_labels[0] == dup_labels[1] {
        failures.push(format!("duplicate session labels collided: {dup_labels:?}"));
    }
    let parsed_empty = parse_loaded_mcp_entries(&serde_json::json!([]));
    if !parsed_empty.is_empty() {
        failures.push("expected empty parsed mcp entries for []".to_string());
    }
}

fn verify_interactive_scroll_and_input(
    root_handle: gpui::WindowHandle<ProbeRoot>,
    cx: &mut App,
    failures: &mut Vec<String>,
) {
    let any_win: AnyWindowHandle = root_handle.into();
    let pane = root_handle
        .read_with(cx, |r, _| r.pane.clone())
        .expect("read ProbeRoot");

    let short_content = "짧은 1줄\n2줄\n3줄\n4줄\n5줄".to_string();
    let short_len = short_content.len();
    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.active_tab = AgentConfigTab::Files;
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: sample_files(),
                    loaded_file: Some(AgentConfigFileContent {
                        root: "claude".to_string(),
                        path: "SHORT.md".to_string(),
                        exists: true,
                        content: short_content.clone(),
                        sha256: "short1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
            );
        });
        window.draw(cx).clear();
    });

    let (ed_center, ed_max_short) = pane.read_with(cx, |p, _| {
        let b = p.editor_scroll.bounds();
        (b.center(), p.editor_scroll.max_offset())
    });
    if f32::from(ed_max_short.height) > 0.0 || f32::from(ed_max_short.width) > 0.0 {
        failures.push(format!(
            "short_file_wheel: expected zero overflow on 5-line file, got ({:.1}, {:.1})",
            f32::from(ed_max_short.width),
            f32::from(ed_max_short.height)
        ));
    }

    let below_offset = pane.read_with(cx, |p, _| {
        let vp = p.editor_scroll.bounds();
        p.editor_byte_offset_for_point(point(vp.left() + px(120.0), vp.bottom() - px(10.0)))
    });
    if below_offset != Some(short_len) {
        failures.push(format!(
            "short_file_below_click: expected Some({short_len}), got {below_offset:?}"
        ));
    }

    pane.read_with(cx, |p, _| {
        p.editor_scroll.set_offset(point(px(0.0), px(-40.0)));
    });
    let intercepted_short = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let ev = wheel_event(ed_center, 0.0, -80.0);
                p.handle_editor_scroll_wheel(&ev, window, cx)
            })
        })
        .expect("short wheel check");
    let short_clamped_off = pane.read_with(cx, |p, _| p.editor_scroll.offset());
    if intercepted_short
        || f32::from(short_clamped_off.x).abs() > 0.5
        || f32::from(short_clamped_off.y).abs() > 0.5
    {
        failures.push(format!(
            "short_file_wheel: intercepted={intercepted_short}, clamped_off=({:.1}, {:.1})",
            f32::from(short_clamped_off.x),
            f32::from(short_clamped_off.y)
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: sample_files(),
                    loaded_file: Some(AgentConfigFileContent {
                        root: "claude".to_string(),
                        path: "LONG.md".to_string(),
                        exists: true,
                        content: make_lines(60, true),
                        sha256: "long60".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
            );
        });
        window.draw(cx).clear();
    });

    let (ed_center, ed_max_long) = pane.read_with(cx, |p, _| {
        (
            p.editor_scroll.bounds().center(),
            p.editor_scroll.max_offset(),
        )
    });
    if f32::from(ed_max_long.height) <= 0.0 || f32::from(ed_max_long.width) <= 0.0 {
        failures.push(format!(
            "long_file_wheel: expected overflow on 60-line file, got ({:.1}, {:.1})",
            f32::from(ed_max_long.width),
            f32::from(ed_max_long.height)
        ));
    }
    let intercepted_long = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let ev = wheel_event(ed_center, 0.0, -160.0);
                p.handle_editor_scroll_wheel(&ev, window, cx)
            })
        })
        .expect("long wheel check");
    if !intercepted_long {
        failures.push("long_file_wheel: overflowing editor failed to intercept wheel".to_string());
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: sample_files(),
                    loaded_file: Some(AgentConfigFileContent {
                        root: "claude".to_string(),
                        path: "WIDE_ONLY.md".to_string(),
                        exists: true,
                        content: format!(
                            "line1\n{}\nline3",
                            "매우긴가로줄_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ_abcdefghijklmnopqrstuvwxyz_끝"
                        ),
                        sha256: "wide5".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
            );
        });
        window.draw(cx).clear();
    });
    let (wide_center, wide_max) = pane.read_with(cx, |p, _| {
        (
            p.editor_scroll.bounds().center(),
            p.editor_scroll.max_offset(),
        )
    });
    if f32::from(wide_max.height) > 0.5 || f32::from(wide_max.width) <= 0.0 {
        failures.push(format!(
            "wide_only_wheel: expected x-only overflow, got ({:.1}, {:.1})",
            f32::from(wide_max.width),
            f32::from(wide_max.height)
        ));
    }
    let wide_y_intercepted = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let ev = wheel_event(wide_center, 0.0, -60.0);
                p.handle_editor_scroll_wheel(&ev, window, cx)
            })
        })
        .expect("wide_only vertical wheel");
    let wide_x_intercepted = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let ev = wheel_event(wide_center, -60.0, 0.0);
                p.handle_editor_scroll_wheel(&ev, window, cx)
            })
        })
        .expect("wide_only horizontal wheel");
    if wide_y_intercepted || !wide_x_intercepted {
        failures.push(format!(
            "wide_only_wheel: expected y_intercepted=false, x_intercepted=true, got y={wide_y_intercepted} x={wide_x_intercepted}"
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: sample_files(),
                    loaded_file: Some(AgentConfigFileContent {
                        root: "claude".to_string(),
                        path: "LONG.md".to_string(),
                        exists: true,
                        content: make_lines(60, true),
                        sha256: "long60".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
            );
        });
        window.draw(cx).clear();
    });

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.focus_editor_at_point(Some(ed_center), window, cx);
        });
        window.draw(cx).clear();
    });

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("end"), cx);
        window.draw(cx).clear();
    });
    let (end_off, end_vp, end_caret_bounds) = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let caret_utf16 = p
                    .selected_text_range(false, window, cx)
                    .map(|s| s.range)
                    .unwrap_or(0..0);
                let b = p.bounds_for_range(caret_utf16, Bounds::default(), window, cx);
                (p.editor_scroll.offset(), p.editor_scroll.bounds(), b)
            })
        })
        .expect("end key bounds");
    if f32::from(end_off.y) >= -100.0 {
        failures.push(format!(
            "keyboard_end: expected editor_scroll to scroll to bottom, got y={:.1}",
            f32::from(end_off.y)
        ));
    }
    if let Some(cb) = end_caret_bounds {
        if f32::from(cb.bottom()) > f32::from(end_vp.bottom()) + 2.0
            || f32::from(cb.top()) < f32::from(end_vp.top()) - 2.0
        {
            failures.push(format!(
                "keyboard_end: caret bounds y=[{:.1}, {:.1}] outside viewport [{:.1}, {:.1}]",
                f32::from(cb.top()),
                f32::from(cb.bottom()),
                f32::from(end_vp.top()),
                f32::from(end_vp.bottom())
            ));
        }
    } else {
        failures.push("keyboard_end: missing bounds_for_range".to_string());
    }

    for _ in 0..3 {
        let _ = any_win.update(cx, |_, window, cx| {
            window.dispatch_keystroke(keystroke("pageup"), cx);
            window.draw(cx).clear();
        });
    }
    let pageup_off = pane.read_with(cx, |p, _| p.editor_scroll.offset());
    if f32::from(pageup_off.y) <= f32::from(end_off.y) + 50.0 {
        failures.push(format!(
            "keyboard_pageup: expected upward scroll from {:.1}, got {:.1}",
            f32::from(end_off.y),
            f32::from(pageup_off.y)
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("home"), cx);
        window.draw(cx).clear();
    });
    let home_off = pane.read_with(cx, |p, _| p.editor_scroll.offset());
    if f32::from(home_off.y).abs() > 1.0 || f32::from(home_off.x).abs() > 1.0 {
        failures.push(format!(
            "keyboard_home: expected (0,0), got ({:.1}, {:.1})",
            f32::from(home_off.x),
            f32::from(home_off.y)
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        window.dispatch_keystroke(keystroke("pagedown"), cx);
        window.dispatch_keystroke(keystroke("down"), cx);
        window.dispatch_keystroke(keystroke("enter"), cx);
        pane.update(cx, |p, cx| {
            p.replace_text_in_range(None, "입력자동스크롤확인", window, cx);
        });
        window.draw(cx).clear();
    });
    let (input_vp, input_caret) = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let sel = p
                    .selected_text_range(false, window, cx)
                    .map(|s| s.range)
                    .unwrap_or(0..0);
                let b = p.bounds_for_range(sel, Bounds::default(), window, cx);
                (p.editor_scroll.bounds(), b)
            })
        })
        .expect("input caret");
    if let Some(cb) = input_caret
        && (f32::from(cb.bottom()) > f32::from(input_vp.bottom()) + 2.0
            || f32::from(cb.top()) < f32::from(input_vp.top()) - 2.0)
    {
        failures.push(format!(
            "keyboard_input: caret y=[{:.1}, {:.1}] outside viewport [{:.1}, {:.1}]",
            f32::from(cb.top()),
            f32::from(cb.bottom()),
            f32::from(input_vp.top()),
            f32::from(input_vp.bottom())
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.read_with(cx, |p, _| {
            let max_o = p.editor_scroll.max_offset();
            p.editor_scroll
                .set_offset(point(-max_o.width * 0.5, -max_o.height * 0.5));
        });
        window.draw(cx).clear();
    });

    let hit_test_ok = any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                let vp = p.editor_scroll.bounds();
                let target_pt = point(vp.left() + px(120.0), vp.top() + px(80.0));
                let idx_utf16 = p.character_index_for_point(target_pt, window, cx)?;
                let roundtrip =
                    p.bounds_for_range(idx_utf16..idx_utf16, Bounds::default(), window, cx)?;
                Some((vp, target_pt, idx_utf16, roundtrip))
            })
        })
        .ok()
        .flatten();
    match hit_test_ok {
        Some((vp, target_pt, idx_utf16, rt)) => {
            if idx_utf16 == 0 {
                failures.push(
                    "scrolled_hit_test: expected non-zero character index when scrolled"
                        .to_string(),
                );
            }
            if (f32::from(rt.center().y) - f32::from(target_pt.y)).abs() > 19.0
                || f32::from(rt.top()) < f32::from(vp.top()) - 5.0
                || f32::from(rt.bottom()) > f32::from(vp.bottom()) + 19.0
            {
                failures.push(format!(
                    "scrolled_hit_test: roundtrip bounds {:?} diverged from target {:?} in vp {:?}",
                    rt, target_pt, vp
                ));
            }
        }
        None => {
            failures.push("scrolled_hit_test: character_index_for_point returned None".to_string())
        }
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: sample_files(),
                    loaded_file: Some(AgentConfigFileContent {
                        root: "codex".to_string(),
                        path: "AGENTS.md".to_string(),
                        exists: true,
                        content: make_lines(5, false),
                        sha256: "agents5".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
            );
        });
        window.draw(cx).clear();
    });
    let reset_off = pane.read_with(cx, |p, _| p.editor_scroll.offset());
    if f32::from(reset_off.x).abs() > 0.5 || f32::from(reset_off.y).abs() > 0.5 {
        failures.push(format!(
            "file_switch_reset: expected (0,0), got ({:.1}, {:.1})",
            f32::from(reset_off.x),
            f32::from(reset_off.y)
        ));
    }

    let _ = any_win.update(cx, |_, window, cx| {
        pane.update(cx, |p, cx| {
            p.set_snapshot_data(
                AgentConfigSnapshotData {
                    files: sample_files(),
                    loaded_file: Some(AgentConfigFileContent {
                        root: "claude".to_string(),
                        path: "CRLF.md".to_string(),
                        exists: true,
                        content: "한글abc\r\n둘째줄\r\n셋째줄".to_string(),
                        sha256: "crlf1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
            );
        });
        window.draw(cx).clear();
    });

    let crlf_and_stale_ok = any_win
        .update(cx, |_, window, cx| {
            let line0_bounds = pane.update(cx, |p, cx| {
                let vp_tl = p.editor_scroll.bounds().origin + point(px(60.0), px(12.0));
                p.focus_editor_at_point(Some(vp_tl), window, cx);
                let cr_utf16 = "한글abc\r".encode_utf16().count();
                p.bounds_for_range(cr_utf16..cr_utf16, Bounds::default(), window, cx)
            });
            pane.update(cx, |p, cx| {
                p.replace_text_in_range(None, "임시추가", window, cx);
            });
            for _ in 0..10 {
                window.dispatch_keystroke(keystroke("backspace"), cx);
            }
            let stale_bounds = pane.update(cx, |p, cx| {
                let sel = p
                    .selected_text_range(false, window, cx)
                    .map(|s| s.range)
                    .unwrap_or(0..0);
                p.bounds_for_range(sel, Bounds::default(), window, cx)
            });
            (line0_bounds, stale_bounds)
        })
        .ok();
    match crlf_and_stale_ok {
        Some((Some(_), Some(_))) => {}
        other => {
            failures.push(format!(
                "crlf_and_stale_bounds_for_range: expected Some bounds before redraw, got {other:?}"
            ));
        }
    }

    let err_probe: AgentConfigLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    let _ = any_win.update(cx, |_, window, cx| {
        let save_ks = Keystroke {
            modifiers: Modifiers {
                platform: cfg!(target_os = "macos"),
                control: cfg!(not(target_os = "macos")),
                ..Default::default()
            },
            key: "s".to_string(),
            key_char: None,
        };
        window.dispatch_keystroke(save_ks, cx);
        pane.update(cx, |p, _| {
            p.layout_probe = Some(Rc::clone(&err_probe));
        });
        window.draw(cx).clear();
        pane.update(cx, |p, _| {
            p.layout_probe = None;
        });
    });
    let probed_err = err_probe.borrow();
    if !probed_err
        .iter()
        .any(|(tag, _)| tag.starts_with("err-banner"))
    {
        failures.push("banner[narrow][dark][error]: missing err-banner probe".to_string());
    }
    for (tag, b) in probed_err.iter() {
        let cw = f32::from(b.size.width);
        let ch = f32::from(b.size.height);
        if cw <= 0.0 || ch <= 0.0 || (cw < 28.0 && ch > 44.0) || f32::from(b.right()) > 650.5 {
            failures.push(format!(
                "banner[narrow][dark][error] {tag}: bad bounds {cw:.1}x{ch:.1} right={:.1}",
                f32::from(b.right())
            ));
        }
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        let pane = cx.new(|cx| {
            let mut p = AgentConfigPane::new(cx);
            p.sync_workspace_context(
                vec![AgentConfigProjectRef {
                    id: "proj-core".to_string(),
                    name: "AgentFlow Core".to_string(),
                }],
                vec![
                    AgentConfigSessionRef {
                        id: "sess-1111aaaa".to_string(),
                        title: "하잉".to_string(),
                        provider: "codex".to_string(),
                    },
                    AgentConfigSessionRef {
                        id: "sess-2222bbbb".to_string(),
                        title: "하잉".to_string(),
                        provider: "codex".to_string(),
                    },
                ],
                Some("sess-1111aaaa"),
                cx,
            );
            p
        });
        let pane_for_win = pane.clone();
        let matrix_failures = Rc::new(RefCell::new(Vec::new()));
        let matrix_failures_win = Rc::clone(&matrix_failures);
        let root_handle = match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| ProbeRoot {
                    pane: pane_for_win,
                    width: 650.0,
                    height: 640.0,
                    matrix_failures: Some(matrix_failures_win),
                })
            },
        ) {
            Ok(h) => h,
            Err(err) => {
                eprintln!("FAIL: failed to open hidden window: {err}");
                std::process::exit(1);
            }
        };

        let mut failures = Vec::new();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let any_win: AnyWindowHandle = root_handle.into();
            let _ = any_win.update(cx, |_, window, cx| {
                window.draw(cx).clear();
            });
            failures.extend(matrix_failures.borrow().iter().cloned());
            verify_interactive_scroll_and_input(root_handle, cx, &mut failures);
        }));

        match outcome {
            Ok(()) if failures.is_empty() => {
                println!(
                    "agent_config_scroll_layout: all matrix, scroll reachability, wheel propagation, cursor autoscroll, and hit-test checks passed"
                );
                std::process::exit(0);
            }
            Ok(()) => {
                for failure in &failures {
                    eprintln!("FAIL: {failure}");
                }
                std::process::exit(1);
            }
            Err(_) => {
                eprintln!("FAIL: unexpected panic in agent_config_scroll_layout");
                std::process::exit(1);
            }
        }
    });
}
