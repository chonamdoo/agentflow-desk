use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::{
    AfCompositionDisposition, AfCompositionItem, AfCompositionKitStatus, AfCompositionListResponse,
    AfCompositionSource,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::features::workflows::af_workflow_codec::{AfStepModelOverride, AfWorkflowModelDefault};
use crate::features::workflows::af_workflow_modal::{
    AfWorkflowModal, AfWorkflowModalCallbacks, AfWorkflowTab,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["features/workflows/af_workflow_modal.rs"];
const LONG_NOTICE_MSG: &str = "https://ci.internal.example.com/projects/platform-core/workflows/release-verification-pipeline.yaml 저장 중 충돌이 발생해 원격 버전을 확인해 주세요.";

const DENSE_YAML: &str = "id: custom-dense\nversion: 2\nentry: plan\nnodes:\n  plan:\n    kind: agent\n    on:\n      ok: build\n  build:\n    kind: agent\n    on:\n      ok: review\n  review:\n    kind: review\n    on:\n      approved: done\n  done:\n    kind: end\n";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AfWorkflowModal, SOURCES;
    "typical", Typical, typical, || sv(&["작업 흐름 편집", "기본 템플릿에서 복제:", "단계 구성", "Claude Sonnet 4.5"]), None;
    "capability-hidden", Typical, capability_hidden, || sv(&["작업 흐름 편집", "기본 템플릿에서 복제:", "단계 구성", "!id:af-wf-model-default-card", "!id:af-step-model-section", "!id:af-review-panel", "!id:af-review-stage-summary", "기본 1단계", "custom-dense ✓", "!text:기본 1단계 · Claude · Claude Sonnet 4.5", "!text:custom-dense ✓ · Claude · Claude Sonnet 4.5", "!text:기본값 · Claude · Claude Sonnet 4.5", "!text:개별 · Claude · Claude Sonnet 4.5 · 높음"]), None;
    "review-enabled", Typical, review_enabled, || sv(&["작업 흐름 편집", "기본 템플릿에서 복제:", "단계 구성", "id:af-wf-model-default-card", "id:af-step-model-section", "id:af-review-panel", "id:af-review-stage-summary", "기본 1단계 · Claude · Claude Sonnet 4.5", "custom-dense ✓ · Claude · Claude Sonnet 4.5", "기본값 · Claude · Claude Sonnet 4.5", "개별 · Claude · Claude Sonnet 4.5 · 높음"]), None;
    "stage-model-unsaved", Typical, stage_model_unsaved, || sv(&["작업 흐름 편집", "단계 구성", "저장 전 · 개별 · Claude · Claude Sonnet 4.5", "저장 전 · 기본값 · Claude · Claude Sonnet 4.5 · 중간", "개별 · Claude · Claude Sonnet 4.5 · 높음"]), None;
    "loading", Empty, loading, || sv(&["작업 흐름 편집", "불러오는 중…", "아직 저장된 사용자 정의 흐름이 없습니다. 위에서 기본 템플릿을 복제해 시작하세요."]), None;
    "edit-dense", Dense, edit_dense, || sv(&["작업 흐름 편집", "1. plan", "2. build", "3. review", "4. done"]), None;
    "yaml-raw", Typical, yaml_raw, || sv(&["작업 흐름 편집", "YAML 원문", "편집 가능"]), None;
    "blocked", Blocked, blocked, || sv(&["작업 흐름 편집", "이 프로젝트의 작업 엔진이 구버전이라 사용자 정의 흐름 실행 전 업데이트가 필요합니다.", "프로젝트 엔진 업데이트"]), None;
    "long-text", LongText, long_text, || sv(&["작업 흐름 편집", LONG_NOTICE_MSG]), None;
);

fn callbacks() -> AfWorkflowModalCallbacks {
    AfWorkflowModalCallbacks {
        on_refresh: Arc::new(|_, _| {}),
        on_refresh_models: Arc::new(|_| {}),
        on_check: Arc::new(|_, _| {}),
        on_save: Arc::new(|_, _| {}),
        on_delete: Arc::new(|_, _| {}),
        on_install_kit: Arc::new(|_| {}),
        on_save_model_default: Arc::new(|_, _, _| {}),
        on_apply_all_model_defaults: Arc::new(|_, _, _| {}),
        on_close: Arc::new(|| {}),
    }
}

fn flow_item(id: &str, label: &str, source: AfCompositionSource, yaml: &str) -> AfCompositionItem {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "selector": id,
        "source": source,
        "readOnly": matches!(source, AfCompositionSource::Builtin),
        "cloneable": matches!(source, AfCompositionSource::Builtin),
        "label": label,
        "summary": "테스트 흐름",
        "disposition": AfCompositionDisposition::Pr,
        "relPath": format!(".af/compositions/{id}.yaml"),
        "yaml": yaml,
        "sha256": "abc123",
        "valid": true,
        "fuelBound": 8
    }))
    .unwrap()
}

fn list_response(supports_custom: bool, has_live: bool) -> AfCompositionListResponse {
    AfCompositionListResponse {
        project: "proj-af".into(),
        kit: AfCompositionKitStatus {
            version: Some("1.0".into()),
            capabilities: Vec::new(),
            supports_custom_workflows: supports_custom,
            supports_custom_report_workflows: supports_custom,
            differs_from_machine: None,
        },
        has_live_runs: has_live,
        active_run_count: u32::from(has_live),
        pinned_composition: None,
        builtins: vec![flow_item(
            "core-stage1",
            "기본 1단계",
            AfCompositionSource::Builtin,
            "id: core-stage1\nversion: 2\nentry: build\nnodes:\n  build:\n    kind: agent\n",
        )],
        customs: vec![flow_item(
            "custom-release",
            "릴리스 흐름",
            AfCompositionSource::Custom,
            "id: custom-release\nversion: 2\nentry: build\nnodes:\n  build:\n    kind: agent\n",
        )],
    }
}

fn stage_model_defaults() -> HashMap<String, AfWorkflowModelDefault> {
    let sonnet = || Some("claude-sonnet-4-5".to_string());
    let steps = HashMap::from([(
        "build".to_string(),
        AfStepModelOverride {
            provider: Some("claude".into()),
            model: sonnet(),
            effort: Some("high".into()),
        },
    )]);
    HashMap::from([
        (
            "core-stage1".to_string(),
            AfWorkflowModelDefault {
                provider: Some("claude".into()),
                model: sonnet(),
                effort: None,
                steps: HashMap::new(),
            },
        ),
        (
            "custom-dense".to_string(),
            AfWorkflowModelDefault {
                provider: Some("claude".into()),
                model: sonnet(),
                effort: None,
                steps,
            },
        ),
    ])
}

fn stage_model_dense_item() -> AfCompositionItem {
    let mut item = flow_item(
        "custom-dense",
        "다단계 검증 흐름",
        AfCompositionSource::Custom,
        DENSE_YAML,
    );
    item.rel_path = Some(".agent-flow/compositions/custom-dense.yaml".into());
    item
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.apply_list_response(list_response(true, false));
    })
}

fn capability_hidden(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state
            .set_capabilities(Some(super::adr35_section5_disabled_caps()));
        let mut resp = list_response(true, false);
        resp.customs.push(stage_model_dense_item());
        m.state.sync_workflow_defaults(stage_model_defaults());
        m.state.apply_list_response(resp);
        m.state.select_flow_by_key("custom-dense");
        m.state.selected_stage_idx = 2;
        m.state
            .review
            .apply_status_result(Ok(super::sample_review_status()));
    })
}

fn review_enabled(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.set_capabilities(Some(super::all_available_caps()));
        let mut resp = list_response(true, false);
        resp.customs.push(stage_model_dense_item());
        m.state.sync_workflow_defaults(stage_model_defaults());
        m.state.apply_list_response(resp);
        m.state.select_flow_by_key("custom-dense");
        m.state.selected_stage_idx = 2;
        m.state
            .review
            .apply_status_result(Ok(super::sample_review_status()));
    })
}

fn stage_model_unsaved(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        let mut resp = list_response(true, false);
        resp.customs.push(stage_model_dense_item());
        m.state.sync_workflow_defaults(stage_model_defaults());
        m.state.apply_list_response(resp);
        m.state.select_flow_by_key("custom-dense");
        m.state
            .select_step_model("plan", Some("claude-sonnet-4-5".into()));
        m.state.select_default_effort(Some("medium".into()));
    })
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.loading = true;
    })
}

fn edit_dense(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        let mut resp = list_response(true, true);
        resp.customs.push(flow_item(
            "custom-dense",
            "다단계 검증 흐름",
            AfCompositionSource::Custom,
            DENSE_YAML,
        ));
        m.state.apply_list_response(resp);
        m.state.select_flow_by_key("custom-dense");
        m.state.select_default_provider(Some("claude"));
        m.state
            .select_default_model(Some("claude-sonnet-4-5".into()));
        m.state.select_step_provider("build", Some("claude"));
    })
}

fn yaml_raw(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.apply_list_response(list_response(true, true));
        m.state.clone_builtin_template("core-stage1");
        m.state.active_tab = AfWorkflowTab::YamlRaw;
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.apply_list_response(list_response(false, true));
        m.state.error_notice_ko = Some("흐름 검증에 실패했습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.apply_list_response(list_response(true, false));
        m.state.conflict_notice_ko = Some(LONG_NOTICE_MSG.into());
    })
}

fn modal_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut AfWorkflowModal) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = AfWorkflowModal::new(cx, callbacks());
        modal.theme_mode = theme;
        modal
            .state
            .set_capabilities(Some(super::all_available_caps()));
        modal
            .state
            .set_registry(super::af_start_modal::sample_registry());
        modal
            .state
            .reset_for_project(1, "proj-af".into(), "데모 저장소".into());
        modal
            .state
            .set_picker_providers(super::af_start_modal::sample_providers());
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}
