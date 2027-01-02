use std::sync::Arc;

use desk_protocol::{
    AfCompositionDisposition, AfCompositionItem, AfCompositionKitStatus, AfCompositionListResponse,
    AfCompositionSource, AfStartRefusalDiagnostic, AfStartRunOutcome, AfTeamCompositionPin,
    ProviderCapabilitiesDto, ProviderDescriptorDto, ProviderRegistry,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::features::workflows::af_start_modal::{
    AfStartModalCallbacks, AfStartProviderChoice, AfStartTaskModal,
};
use crate::features::workflows::af_workflow_codec::{AfStepModelOverride, AfWorkflowModelDefault};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::model_picker::{PickerModelOption, PickerProvider};

const SOURCES: &[&str] = &["features/workflows/af_start_modal.rs"];
const LONG_REFUSAL_ERR: &str = "https://ci.internal.example.com/projects/platform-core/af/compositions/release-gate-v2.yaml 검증에 실패했습니다. 실행 전 구성 파일을 확인해 주세요.";
const LONG_TEAM_PIN_PATH: &str =
    ".agent-flow/compositions/platform-release-gate-with-security-checks-v2.yaml";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AfStartModal, SOURCES;
    "typical", Typical, typical, || sv(&["새 작업 시작", "기본 1단계", "Claude Sonnet 4.5", "시작하기"]), None;
    "capability-hidden", Typical, capability_hidden, || sv(&["새 작업 시작", "기본 1단계", "Sonnet", "시작하기", "!id:af-review-preflight-banner", "!id:af-start-model-source-badge", "!text:최대", "Haiku", "id:af-start-managed-notice", "!text:기본 1단계 · Claude · Sonnet", "!text:1개 단계 개별 모델", "!text:이 실행에서 직접 변경됨"]), None;
    "codex-host", Typical, codex_host, || sv(&["codex 관리 모드 비용 미관측 · 모델 없이 host 세션 워커로 시작합니다.", "!id:af-start-model-row", "!id:af-start-managed-notice"]), None;
    "review-enabled", Typical, review_enabled, || sv(&["새 작업 시작", "Sonnet", "최대", "Haiku", "시작하기", "id:af-review-preflight-banner", "id:af-start-model-source-badge", "기본 1단계 · Claude · Sonnet", "1개 단계 개별 모델", "흐름 기본값 적용됨"]), None;
    "loading", Empty, loading, || sv(&["새 작업 시작", "기본 개발 흐름", "버그 수정"]), None;
    "loading-model-badge", Empty, loading_model_badge, || sv(&["새 작업 시작", "기본 개발 흐름 · Claude · Claude Sonnet 4.5", "버그 수정"]), None;
    "loading-model-badge-hidden", Empty, loading_model_badge_hidden, || sv(&["새 작업 시작", "기본 개발 흐름", "버그 수정", "!text:기본 개발 흐름 · Claude · Claude Sonnet 4.5"]), None;
    "dense", Dense, dense, || sv(&["새 작업 시작", "Claude", "Claude Sonnet 4.5", "높음", "이 실행에서 직접 변경됨", "custom-release (이 저장소) · Claude · Claude Sonnet 4.5"]), None;
    "blocked", Blocked, blocked, || sv(&["새 작업 시작", "실행 구성을 불러오지 못해 새 작업을 시작할 수 없습니다."]), None;
    "team-pinned-path", Blocked, team_pinned_path, || sv(&["새 작업 시작", "실행 불가", "기본 1단계 · 선택 불가", LONG_TEAM_PIN_PATH]), None;
    "long-text", LongText, long_text, || sv(&["새 작업 시작", "작업을 시작하지 못했습니다. 연결 상태와 프로젝트 설정을 확인해 주세요.", LONG_REFUSAL_ERR]), None;
);

pub(super) fn sample_registry() -> ProviderRegistry {
    let make = |id: &str, name: &str| ProviderDescriptorDto {
        id: id.into(),
        display_name: name.into(),
        enabled: true,
        capabilities: ProviderCapabilitiesDto {
            reasoning_effort: true,
            af_coding_delegation: true,
            ..Default::default()
        },
        usage_mode: if id == "codex" {
            "cumulative_thread".to_string()
        } else {
            String::new()
        },
        ..Default::default()
    };
    ProviderRegistry::new(vec![make("claude", "Claude"), make("codex", "Codex")])
}

pub(super) fn sample_providers() -> Vec<PickerProvider> {
    vec![PickerProvider {
        id: "claude".into(),
        display_name: "Claude".into(),
        supports_effort: true,
        models: vec![PickerModelOption {
            id: "claude-sonnet-4-5".into(),
            label: "Claude Sonnet 4.5".into(),
            resolved_id: Some("claude-sonnet-4-5".into()),
            is_default: true,
            efforts: vec!["medium".into(), "high".into()],
            default_effort: Some("medium".into()),
            description: Some("균형 잡힌 코딩 모델".into()),
            service_tiers: Vec::new(),
        }],
        discovery_status: Some("live".into()),
        discovery_error: None,
        discovery_failure_kind: None,
        omitted_model_count: 0,
        omitted_model_reasons: Vec::new(),
        dropped_models: Default::default(),
    }]
}

fn callbacks() -> AfStartModalCallbacks {
    AfStartModalCallbacks {
        on_submit: Arc::new(|_| {}),
        on_open_workflow_editor: Arc::new(|_, _| {}),
        on_install_kit: Arc::new(|_| {}),
        on_refresh_models: Arc::new(|_| {}),
        on_open_tasks_pr: Arc::new(|| {}),
        on_close: Arc::new(|| {}),
    }
}

fn flow_item(
    id: &str,
    label: &str,
    summary: &str,
    source: AfCompositionSource,
) -> AfCompositionItem {
    serde_json::from_value(serde_json::json!({
        "id": id, "selector": id, "source": source,
        "readOnly": matches!(source, AfCompositionSource::Builtin),
        "cloneable": matches!(source, AfCompositionSource::Builtin),
        "label": label, "summary": summary,
        "disposition": AfCompositionDisposition::Pr, "valid": true, "fuelBound": 12
    }))
    .unwrap()
}

fn sample_list(customs: Vec<AfCompositionItem>) -> AfCompositionListResponse {
    AfCompositionListResponse {
        project: "proj-af".into(),
        kit: AfCompositionKitStatus {
            version: Some("2.0.0-alpha.2".into()),
            capabilities: vec!["afdesk/5".into(), "afdesk/12".into()],
            supports_custom_workflows: true,
            supports_custom_report_workflows: true,
            differs_from_machine: Some(false),
        },
        has_live_runs: false,
        active_run_count: 0,
        pinned_composition: None,
        builtins: vec![
            flow_item(
                "core-stage1",
                "기본 1단계",
                "구현과 검증을 한 번에 진행합니다.",
                AfCompositionSource::Builtin,
            ),
            flow_item(
                "bugfix",
                "버그 수정",
                "원인 재현 후 수정 PR을 만듭니다.",
                AfCompositionSource::Builtin,
            ),
        ],
        customs,
    }
}

fn one_step_override() -> std::collections::HashMap<String, AfStepModelOverride> {
    std::collections::HashMap::from([(
        "work".to_string(),
        AfStepModelOverride {
            provider: Some("claude".into()),
            model: Some("haiku".into()),
            effort: Some("low".into()),
        },
    )])
}

fn flow_model_default() -> AfWorkflowModelDefault {
    AfWorkflowModelDefault {
        provider: Some("claude".into()),
        model: Some("claude-sonnet-4-5".into()),
        effort: Some("medium".into()),
        steps: Default::default(),
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state.apply_compositions(sample_list(Vec::new()));
        m.state
            .title_composer
            .replace_text_in_range(None, "목록 필터 개선");
        m.state
            .task_composer
            .replace_text_in_range(None, "상태 칩 필터를 추가합니다.");
    })
}

fn capability_hidden(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state
            .set_capabilities(Some(super::adr35_section5_disabled_caps()));
        m.state.set_picker_providers(vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            models: vec![
                PickerModelOption {
                    id: "sonnet".into(),
                    label: "Sonnet".into(),
                    resolved_id: Some("claude-sonnet-5-5".into()),
                    is_default: true,
                    efforts: vec!["medium".into(), "high".into(), "max".into()],
                    default_effort: Some("medium".into()),
                    description: None,
                    service_tiers: Vec::new(),
                },
                PickerModelOption {
                    id: "haiku".into(),
                    label: "Haiku".into(),
                    resolved_id: Some("claude-haiku".into()),
                    is_default: false,
                    efforts: vec!["low".into()],
                    default_effort: Some("low".into()),
                    description: None,
                    service_tiers: Vec::new(),
                },
            ],
            discovery_status: Some("live".into()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }]);
        m.state.apply_compositions(sample_list(Vec::new()));
        let def = AfWorkflowModelDefault {
            provider: Some("claude".into()),
            model: Some("sonnet".into()),
            effort: Some("max".into()),
            steps: one_step_override(),
        };
        m.state
            .sync_workflow_defaults([("core-stage1".into(), def)].into());
        m.state.select_model(Some("sonnet".into()));
        m.state.review_status = Some(super::sample_review_status());
        m.state.review_preflight = Some(super::sample_review_preflight());
    })
}

fn codex_host(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state.set_capabilities(None);
        m.state
            .select_provider(AfStartProviderChoice::Provider("codex".into()));
    })
}

fn review_enabled(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state.set_capabilities(Some(super::all_available_caps()));
        m.state.set_picker_providers(vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            models: vec![
                PickerModelOption {
                    id: "sonnet".into(),
                    label: "Sonnet".into(),
                    resolved_id: Some("claude-sonnet-5-5".into()),
                    is_default: true,
                    efforts: vec!["medium".into(), "high".into(), "max".into()],
                    default_effort: Some("medium".into()),
                    description: None,
                    service_tiers: Vec::new(),
                },
                PickerModelOption {
                    id: "haiku".into(),
                    label: "Haiku".into(),
                    resolved_id: Some("claude-haiku".into()),
                    is_default: false,
                    efforts: vec!["low".into()],
                    default_effort: Some("low".into()),
                    description: None,
                    service_tiers: Vec::new(),
                },
            ],
            discovery_status: Some("live".into()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }]);
        m.state.apply_compositions(sample_list(Vec::new()));
        let def = AfWorkflowModelDefault {
            provider: Some("claude".into()),
            model: Some("sonnet".into()),
            effort: Some("max".into()),
            steps: one_step_override(),
        };
        m.state
            .sync_workflow_defaults([("core-stage1".into(), def)].into());
        m.state.review_status = Some(super::sample_review_status());
        m.state.review_preflight = Some(super::sample_review_preflight());
    })
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state.loading_compositions = true;
    })
}

fn loading_model_badge(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state
            .sync_workflow_defaults([("core-stage1".into(), flow_model_default())].into());
    })
}

fn loading_model_badge_hidden(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state
            .set_capabilities(Some(super::adr35_section5_disabled_caps()));
        m.state
            .sync_workflow_defaults([("core-stage1".into(), flow_model_default())].into());
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state.apply_compositions(sample_list(vec![
            flow_item(
                "custom-release",
                "릴리스 검증",
                "배포 전 테스트를 실행합니다.",
                AfCompositionSource::Custom,
            ),
            flow_item(
                "custom-audit",
                "보안 감사",
                "변경된 경계를 점검합니다.",
                AfCompositionSource::Custom,
            ),
        ]));
        let def = AfWorkflowModelDefault {
            provider: Some("claude".into()),
            model: Some("claude-sonnet-4-5".into()),
            effort: Some("high".into()),
            steps: Default::default(),
        };
        m.state
            .sync_workflow_defaults([("custom-release".into(), def)].into());
        m.state.select_composition("custom-release".into());
        m.state
            .select_provider(AfStartProviderChoice::Provider("claude".into()));
        m.state.select_model(Some("claude-sonnet-4-5".into()));
        m.state.select_effort(Some("high".into()));
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        m.state.apply_compositions(sample_list(Vec::new()));
        let diag: AfStartRefusalDiagnostic = serde_json::from_value(serde_json::json!({
            "code": "kit_too_old", "exitCode": 2, "message": "kit update required"
        }))
        .unwrap();
        m.state.apply_start_result(Ok(AfStartRunOutcome::Refused {
            status: 400,
            diagnostic: diag,
            stdout: String::new(),
            stderr: "kit out of date".into(),
        }));
        m.state.validation_error_ko =
            Some("실행 구성을 불러오지 못해 새 작업을 시작할 수 없습니다.".into());
    })
}

fn team_pinned_path(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "데모 저장소", |m| {
        let blocked_item = |id: &str, label: &str| -> AfCompositionItem {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "selector": id,
                "source": "builtin",
                "readOnly": true,
                "cloneable": true,
                "label": label,
                "summary": "팀 고정 경로와 충돌합니다.",
                "disposition": "pr",
                "valid": true,
                "pinned": false,
                "selectable": false,
                "blockedReason": "path pin unsupported",
                "teamPinConflict": {
                    "code": "composition_conflicts_team_pin",
                    "message": "path pin unsupported",
                    "pinnedLabel": format!("the graph at {LONG_TEAM_PIN_PATH}"),
                    "routable": false
                }
            }))
            .unwrap()
        };
        m.state.apply_compositions(AfCompositionListResponse {
            project: "proj-af".into(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Path {
                path: LONG_TEAM_PIN_PATH.into(),
                blob_digest: "abc123def456".into(),
                label: format!("the graph at {LONG_TEAM_PIN_PATH}"),
                routable: false,
                reason: Some("path pin is not runnable from af start yet".into()),
                source: ".agent-flow/team.yaml".into(),
            }),
            builtins: vec![
                blocked_item("core-stage1", "기본 1단계"),
                blocked_item("bugfix", "버그 수정"),
            ],
            customs: Vec::new(),
        });
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, "매우긴저장소이름", |m| {
        m.state.apply_compositions(sample_list(Vec::new()));
        m.state.apply_start_result(Err(LONG_REFUSAL_ERR.into()));
        m.state.diagnostics_open = true;
    })
}

fn modal_view(
    fx: &mut FixtureCx,
    project_name: &str,
    configure: impl FnOnce(&mut AfStartTaskModal) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let project_name = project_name.to_string();
    let modal = fx.app.new(|cx| {
        let mut modal = AfStartTaskModal::new(cx, callbacks());
        modal.theme_mode = theme;
        modal
            .state
            .set_capabilities(Some(super::all_available_caps()));
        modal.state.set_registry(sample_registry());
        modal
            .state
            .reset_for_project("proj-af".into(), project_name, "claude".into());
        modal.state.set_picker_providers(sample_providers());
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
