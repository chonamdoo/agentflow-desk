pub(crate) mod incident_action;

use crate::theme::dim;
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{
    render_fill_column, render_mono_caption, render_row_between, render_row_between_tight,
    render_row_title_semibold, render_surface_card_column, render_ui_title_semibold,
    render_wrap_row, render_wrap_row_between, render_wrap_row_tight,
};
use desk_ui_kit::lang_format;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::ops_studios::{
    SPOT_CHECK_NOTE_MAX, SpotCheckVerdict, normalize_spot_check_note,
};
use desk_protocol::{
    Capabilities, CapabilityId, DEFAULT_MAX_CONCURRENT_BUILDS, DEFAULT_MAX_FIX_ATTEMPTS,
    DeskClient, DeskError, FactoryAdmitRequest, FactoryAutonomyMode, FactoryItemRecord,
    FactoryLessonRecord, FactoryLoopRecord, FactoryProjectState, FactoryScorecard,
    FactoryTuningSettings, FactoryWorkerStatus, IncidentRecordEntry, IncidentsStoreResponse,
    MAX_FACTORY_FIX_ATTEMPTS, PostMergeHumanReason, PostMergeResult, PostMergeRevertCheck,
    PostMergeSignalSource, PostMergeState, PostMergeWatchSettings, ProjectVisionResponse,
    ProjectVisionSave, build_factory_autonomy_patch, is_capability_available,
    parse_vision_conflict, sanitize_factory_limits_payload,
};
use gpui::{
    App, AvailableSpace, Bounds, ContentMask, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, ScrollHandle, ShapedLine,
    SharedString, Styled, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine,
    div, prelude::*, px, rgb, rgba, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::composer::{
    ComposerBuffer, CursorBlink, compute_wrapped_caret, floor_char_boundary,
    paint_wrapped_selection,
};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, border, component_size,
    danger_pill_colors, factory_incidents_layout, panel_border, primary_action_style, radius,
    space, status_pill, type_scale,
};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::nara::{NaraFlowStep, PartState, nara_flow};
use crate::ui_components::{
    ChildLayoutProbe, probe_div_children, render_centered_block_scroll_viewport,
    render_pill_toggle_button, render_primary_button, render_secondary_button,
    render_secondary_button_frame, render_segmented_toggle_group, render_segmented_toggle_item,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FactoryIncidentsTab {
    #[default]
    Factory,
    Vision,
    Incidents,
}

impl FactoryIncidentsTab {
    pub const ALL: [Self; 3] = [Self::Factory, Self::Vision, Self::Incidents];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Factory => lang.text("팩토리 보드", "Factory board"),
            Self::Vision => lang.text("비전 문서", "Vision doc"),
            Self::Incidents => lang.text("장애 접수", "Incidents"),
        }
    }

    pub fn subtitle(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Factory => {
                lang.text("실행 방식을 고르고 할 일을 추가하거나 자동 개발 진행 상황을 확인합니다.", "Choose how work runs, add tasks, or check automated development progress.")
            }
            Self::Vision => {
                lang.text("자동 실행의 기준이 되는 목표, 대상 사용자, 원칙, 제외 범위, 품질 기준을 마크다운으로 관리합니다.", "Manage the goals, users, principles, scope limits, and quality bar that guide automation, in Markdown.")
            }
            Self::Incidents => {
                lang.text("발생한 문제를 초안으로 기록하고 검토·승인·게시 단계를 직접 결정합니다.", "Record problems as drafts and decide on review, approval, and publishing yourself.")
            }
        }
    }
}

pub const VISION_STARTER_TEMPLATE: &str = "\
# 목표
- 이 프로젝트가 해결하려는 핵심 문제와 목표를 적습니다.

# 대상 사용자
- 이 기능을 실제로 사용하는 대상과 주요 사용 상황을 적습니다.

# 원칙
- 구현할 때 반드시 지켜야 할 설계·운영 원칙을 적습니다.

# 제외 범위
- 이번 단계에서 자동으로 건드리지 않을 범위를 적습니다.

# 품질 기준
- 완료 전 반드시 통과해야 할 테스트와 검증 기준을 적습니다.

# 수정 금지 경로
- `auth/**`
- `billing/**`
";

pub const VISION_STARTER_TEMPLATE_EN: &str = "\
# Goals
- Describe the core problem this project solves and its goals.

# Users
- Describe who uses this feature and in what situations.

# Principles
- List the design and operating principles every change must follow.

# Out of scope
- List what automation must not touch at this stage.

# Quality bar
- List the tests and checks that must pass before work is done.

# Protected paths
- `auth/**`
- `billing/**`
";

pub const fn autonomy_mode_label(mode: FactoryAutonomyMode, lang: NaraDisplayLang) -> &'static str {
    match mode {
        FactoryAutonomyMode::Manual => lang.text("직접 실행", "Manual"),
        FactoryAutonomyMode::Assisted => lang.text("제안 후 승인", "Suggest, then approve"),
        FactoryAutonomyMode::SoftwareFactory => {
            lang.text("자동 개발 · 사람 머지", "Automated · human merge")
        }
        FactoryAutonomyMode::DarkFactory => lang.text("무인 자동 운영", "Fully autonomous"),
    }
}

pub const fn autonomy_mode_description(
    mode: FactoryAutonomyMode,
    lang: NaraDisplayLang,
) -> &'static str {
    match mode {
        FactoryAutonomyMode::Manual => lang.text("사용자가 작업을 직접 추가하고 실행할 때만 동작합니다.", "Runs only when you add and start work yourself."),
        FactoryAutonomyMode::Assisted => lang.text("할 일을 찾아 제안하면, 사용자가 승인한 뒤 실행합니다.", "Finds and suggests work, then runs it after you approve."),
        FactoryAutonomyMode::SoftwareFactory => {
            lang.text("비전 문서를 기준으로 구현·검증·PR까지 자동 진행하고, 머지만 사람이 승인합니다.", "Builds, verifies, and opens PRs from the vision doc. Only merging needs a person.")
        }
        FactoryAutonomyMode::DarkFactory => {
            lang.text("비전 문서와 안전 기준을 통과하면 탐색부터 완료까지 자동으로 반복 실행합니다.", "Repeats everything from discovery to completion once the vision doc and safety checks pass.")
        }
    }
}

pub const DAILY_BUDGET_LABEL_KO: &str = "일일 예산 (USD)";
pub const DAILY_BUDGET_LABEL_EN: &str = "Daily budget (USD)";
pub const DAILY_SPEND_TODAY_PREFIX_KO: &str = "오늘 사용";
pub const DAILY_SPEND_TODAY_PREFIX_EN: &str = "Spent today";
pub const DAILY_BUDGET_HELPER_KO: &str = "하루 동안 공장이 새 작업을 시작할 수 있는 비용 한도예요. 넘으면 새 작업만 멈추고, 다음 자정에 풀려요.";
pub const DAILY_BUDGET_HELPER_EN: &str = "The most the factory can spend on starting new work in a day. When it is exceeded, only new work stops, and it resumes at the next midnight.";
pub const DAILY_BUDGET_SAVE_BUTTON_KO: &str = "예산 저장";
pub const DAILY_BUDGET_SAVE_BUTTON_EN: &str = "Save budget";
pub const DAILY_BUDGET_GATE_HINT_KO: &str = "공장 모드를 켜려면 일일 예산을 먼저 저장해 주세요.";
pub const DAILY_BUDGET_GATE_HINT_EN: &str = "Save a daily budget before turning on a factory mode.";
pub const DAILY_BUDGET_REQUIRED_ERROR_KO: &str = "일일 예산이 없어 공장 모드를 켤 수 없어요.";
pub const DAILY_BUDGET_REQUIRED_ERROR_EN: &str =
    "A factory mode can't be turned on without a daily budget.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DailyBudgetInputState {
    Empty,
    Valid(f64),
    Invalid,
}

pub fn is_valid_daily_budget_usd(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

pub fn parse_daily_budget_input(raw: &str) -> DailyBudgetInputState {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return DailyBudgetInputState::Empty;
    }
    match trimmed.parse::<f64>() {
        Ok(value) if is_valid_daily_budget_usd(value) => DailyBudgetInputState::Valid(value),
        _ => DailyBudgetInputState::Invalid,
    }
}

pub fn saved_daily_budget_usd(limits: Option<&Value>) -> Option<f64> {
    limits
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("dailyBudgetUsd"))
        .and_then(Value::as_f64)
        .filter(|&budget| is_valid_daily_budget_usd(budget))
}

pub fn format_daily_budget_input(budget_usd: Option<f64>) -> String {
    match budget_usd.filter(|&value| is_valid_daily_budget_usd(value)) {
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

pub fn format_daily_spend_summary(
    spend_today_usd: Option<f64>,
    daily_budget_usd: Option<f64>,
    lang: NaraDisplayLang,
) -> Option<String> {
    let prefix = lang.text(DAILY_SPEND_TODAY_PREFIX_KO, DAILY_SPEND_TODAY_PREFIX_EN);
    let spend = spend_today_usd
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| if v == 0.0 { 0.0 } else { v })?;
    let budget = daily_budget_usd.filter(|&v| is_valid_daily_budget_usd(v));
    Some(match budget {
        Some(limit) => format!("{prefix} ${spend:.2} / ${limit:.2}"),
        None => format!("{prefix} ${spend:.2}"),
    })
}

pub const fn is_factory_autonomy_mode(mode: FactoryAutonomyMode) -> bool {
    matches!(
        mode,
        FactoryAutonomyMode::SoftwareFactory | FactoryAutonomyMode::DarkFactory
    )
}

pub const fn can_clear_daily_budget(mode: FactoryAutonomyMode) -> bool {
    !is_factory_autonomy_mode(mode)
}

pub fn can_save_daily_budget(
    input_state: DailyBudgetInputState,
    mode: FactoryAutonomyMode,
    busy: bool,
) -> bool {
    if busy {
        return false;
    }
    match input_state {
        DailyBudgetInputState::Valid(_) => true,
        DailyBudgetInputState::Empty => can_clear_daily_budget(mode),
        DailyBudgetInputState::Invalid => false,
    }
}

pub fn can_submit_daily_budget(
    input_state: DailyBudgetInputState,
    mode: Option<FactoryAutonomyMode>,
    has_loaded_limits: bool,
    busy: bool,
) -> bool {
    let Some(mode) = mode else {
        return false;
    };
    if !has_loaded_limits {
        return false;
    }
    can_save_daily_budget(input_state, mode, busy)
}

pub fn is_autonomy_mode_button_enabled(
    mode: FactoryAutonomyMode,
    saved_daily_budget_usd: Option<f64>,
    busy: bool,
) -> bool {
    if busy {
        return false;
    }
    if is_factory_autonomy_mode(mode) {
        return saved_daily_budget_usd.is_some_and(is_valid_daily_budget_usd);
    }
    true
}

fn should_apply_admit_response(
    current_generation: u64,
    request_generation: u64,
    active_project_id: Option<&str>,
    request_project_id: &str,
) -> bool {
    current_generation == request_generation && active_project_id == Some(request_project_id)
}

fn should_apply_autonomy_mutation_response(
    current_generation: u64,
    request_generation: u64,
    active_project_id: Option<&str>,
    request_project_id: &str,
) -> bool {
    current_generation == request_generation && active_project_id == Some(request_project_id)
}

fn resolve_factory_item_title(item: &Value, work_key: &str) -> String {
    item.get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            item.get("issue")
                .and_then(|issue| issue.get("title"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(work_key)
        .to_string()
}

fn outgoing_limits_map(current_limits: Option<&Value>) -> serde_json::Map<String, Value> {
    let mut map = current_limits
        .map(sanitize_factory_limits_payload)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    map.remove("postMergeWatch");
    if let Some(value) = map.get_mut("maxFixAttempts")
        && let Some(n) = value.as_u64()
        && n > u64::from(MAX_FACTORY_FIX_ATTEMPTS)
    {
        *value = Value::from(MAX_FACTORY_FIX_ATTEMPTS);
    }
    if let Some(value) = map.get_mut("maxConcurrentBuilds")
        && let Some(n) = value.as_u64()
        && n < 1
    {
        *value = Value::from(DEFAULT_MAX_CONCURRENT_BUILDS);
    }
    map
}

fn merge_preserved_local_post_merge_watch(
    current_limits: Option<&Value>,
    mut next_limits: Value,
) -> Value {
    if let Some(watch) = current_limits
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("postMergeWatch"))
        && let Some(target) = next_limits.as_object_mut()
    {
        target.insert("postMergeWatch".to_string(), watch.clone());
    }
    next_limits
}

pub fn build_daily_budget_limits(
    current_limits: Option<&Value>,
    daily_budget_usd: Option<f64>,
) -> Option<Value> {
    let mut map = outgoing_limits_map(current_limits);
    match daily_budget_usd {
        Some(budget) => {
            if !is_valid_daily_budget_usd(budget) {
                return None;
            }
            let num = serde_json::Number::from_f64(budget)?;
            map.insert("dailyBudgetUsd".to_string(), Value::Number(num));
        }
        None => {
            map.remove("dailyBudgetUsd");
        }
    }
    Some(Value::Object(map))
}

pub fn build_autonomy_payload_with_budget(
    mode: FactoryAutonomyMode,
    current_limits: Option<&Value>,
    daily_budget_usd: Option<f64>,
) -> Option<Value> {
    let mut limits = build_daily_budget_limits(current_limits, daily_budget_usd)?;
    if mode == FactoryAutonomyMode::DarkFactory
        && let Some(map) = limits.as_object_mut()
    {
        map.insert("specApproval".to_string(), Value::Bool(false));
    }
    Some(json!({
        "mode": mode.as_str(),
        "limits": limits,
    }))
}

pub fn build_autonomy_mode_payload(
    mode: FactoryAutonomyMode,
    current_limits: Option<&Value>,
) -> Value {
    let mut map = outgoing_limits_map(current_limits);
    if mode == FactoryAutonomyMode::DarkFactory {
        map.insert("specApproval".to_string(), Value::Bool(false));
    }
    if map.is_empty() {
        json!({
            "mode": mode.as_str(),
        })
    } else {
        json!({
            "mode": mode.as_str(),
            "limits": Value::Object(map),
        })
    }
}

pub fn saved_spec_approval_enabled(limits: Option<&Value>) -> bool {
    limits
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("specApproval"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn build_autonomy_payload_with_spec_approval(
    mode: FactoryAutonomyMode,
    current_limits: Option<&Value>,
    enabled: bool,
) -> Value {
    let mut map = outgoing_limits_map(current_limits);
    let effective_enabled = if mode == FactoryAutonomyMode::DarkFactory {
        false
    } else {
        enabled
    };
    map.insert("specApproval".to_string(), Value::Bool(effective_enabled));
    json!({
        "mode": mode.as_str(),
        "limits": Value::Object(map),
    })
}

pub fn saved_max_concurrent_builds(limits: Option<&Value>) -> u32 {
    limits
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("maxConcurrentBuilds"))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v >= 1)
        .unwrap_or(DEFAULT_MAX_CONCURRENT_BUILDS)
}

pub fn saved_max_fix_attempts(limits: Option<&Value>) -> u32 {
    limits
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("maxFixAttempts"))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .map(|v| v.min(MAX_FACTORY_FIX_ATTEMPTS))
        .unwrap_or(DEFAULT_MAX_FIX_ATTEMPTS)
}

pub fn saved_learn_from_reviews(loop_record: Option<&FactoryLoopRecord>) -> bool {
    loop_record
        .map(FactoryLoopRecord::tuning)
        .unwrap_or_default()
        .effective_learn_from_reviews()
}

fn apply_saved_tuning_to_factory_state(
    state: &mut FactoryProjectState,
    saved_loop: FactoryLoopRecord,
    enabled: bool,
) {
    if let Some(loop_rec) = state.loop_state.as_mut() {
        if let Some(saved_tuning) = saved_loop.loop_data.get("tuning") {
            if let Some(obj) = loop_rec.loop_data.as_object_mut() {
                obj.insert("tuning".to_string(), saved_tuning.clone());
            }
        } else if let Some(obj) = loop_rec.loop_data.as_object_mut() {
            let tuning = obj.entry("tuning".to_string()).or_insert_with(|| json!({}));
            if let Some(tuning_obj) = tuning.as_object_mut() {
                tuning_obj.insert("learnFromReviews".to_string(), Value::Bool(enabled));
            }
        }
    } else {
        state.loop_state = Some(saved_loop);
    }
}

fn can_edit_factory_tuning_flags(
    busy: bool,
    loading: bool,
    has_client: bool,
    has_project: bool,
    has_mode: bool,
    has_loaded_limits: bool,
) -> bool {
    !busy && !loading && has_client && has_project && has_mode && has_loaded_limits
}

pub fn build_autonomy_payload_with_max_concurrent_builds(
    mode: FactoryAutonomyMode,
    current_limits: Option<&Value>,
    value: u32,
) -> Result<Value, DeskError> {
    if value < 1 {
        return Err(DeskError::InvalidConfig(
            "maxConcurrentBuilds must be a positive integer".to_string(),
        ));
    }
    let mut map = outgoing_limits_map(current_limits);
    map.insert("maxConcurrentBuilds".to_string(), Value::from(value));
    if mode == FactoryAutonomyMode::DarkFactory {
        map.insert("specApproval".to_string(), Value::Bool(false));
    }
    build_factory_autonomy_patch(mode, Some(&Value::Object(map)), None)
}

pub fn build_autonomy_payload_with_max_fix_attempts(
    mode: FactoryAutonomyMode,
    current_limits: Option<&Value>,
    value: u32,
) -> Result<Value, DeskError> {
    if value > MAX_FACTORY_FIX_ATTEMPTS {
        return Err(DeskError::InvalidConfig(format!(
            "maxFixAttempts must be an integer between 0 and {MAX_FACTORY_FIX_ATTEMPTS}"
        )));
    }
    let mut map = outgoing_limits_map(current_limits);
    map.insert("maxFixAttempts".to_string(), Value::from(value));
    if mode == FactoryAutonomyMode::DarkFactory {
        map.insert("specApproval".to_string(), Value::Bool(false));
    }
    build_factory_autonomy_patch(mode, Some(&Value::Object(map)), None)
}

pub fn build_autonomy_payload_with_learn_from_reviews(
    mode: FactoryAutonomyMode,
    enabled: bool,
) -> Result<Value, DeskError> {
    build_factory_autonomy_patch(
        mode,
        None,
        Some(&FactoryTuningSettings {
            spot_check_percent: None,
            learn_from_reviews: Some(enabled),
        }),
    )
}

pub fn factory_fix_attempts_badge(
    item: &FactoryItemRecord,
    lang: NaraDisplayLang,
) -> Option<(String, StatusTone)> {
    let attempts = item.fix_attempts();
    if attempts == 0 {
        return None;
    }
    let max = item.max_fix_attempts();
    let label = match max {
        Some(limit) if attempts > limit => lang_format!(
            lang,
            "수정 {attempts}회 (상한 {limit}회)",
            "{attempts} fixes (limit {limit})"
        ),
        Some(limit) => lang_format!(
            lang,
            "수정 {attempts}/{limit}회",
            "{attempts}/{limit} fixes"
        ),
        None => lang_format!(lang, "수정 {attempts}회", "{attempts} fixes"),
    };
    let tone = match item.stage.as_str() {
        "held" => StatusTone::Needs,
        "merged" | "watching" | "rejected" | "reverted" | "failed" => StatusTone::Idle,
        _ => StatusTone::Running,
    };
    Some((label, tone))
}

pub fn factory_spec_approval_badge(
    item: &FactoryItemRecord,
    lang: NaraDisplayLang,
) -> Option<(&'static str, StatusTone)> {
    let state = item
        .item
        .get("specApproval")
        .and_then(|s| s.get("state"))
        .and_then(Value::as_str)?;
    match state {
        "pending" if item.stage == "building" => Some((
            lang.text("계획 승인 대기", "Plan awaiting approval"),
            StatusTone::Needs,
        )),
        "changes_requested" => Some((
            lang.text("계획 수정 요청", "Plan changes requested"),
            StatusTone::Failed,
        )),
        "approved" => Some((lang.text("계획 승인됨", "Plan approved"), StatusTone::Done)),
        _ => None,
    }
}

pub fn post_merge_result_badge(
    result: PostMergeResult,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match result {
        PostMergeResult::Watching => (lang.text("감시 중", "Watching"), StatusTone::Running),
        PostMergeResult::Passed => (lang.text("통과", "Passed"), StatusTone::Done),
        PostMergeResult::Failed => (lang.text("실패", "Failed"), StatusTone::Failed),
        PostMergeResult::Unknown => (lang.text("확인 못 함", "Not confirmed"), StatusTone::Needs),
    }
}

pub fn post_merge_signal_label(
    source: PostMergeSignalSource,
    lang: NaraDisplayLang,
) -> &'static str {
    match source {
        PostMergeSignalSource::Ci => "CI",
        PostMergeSignalSource::Deployment => lang.text("배포", "Deployment"),
        PostMergeSignalSource::Health => lang.text("서비스 응답", "Service response"),
        PostMergeSignalSource::Unknown => lang.text("확인 못 함", "Not confirmed"),
    }
}

pub fn post_merge_revert_check_label(
    check: PostMergeRevertCheck,
    lang: NaraDisplayLang,
) -> &'static str {
    match check {
        PostMergeRevertCheck::Exact => lang.text(
            "이 병합을 그대로 되돌리는 내용입니다",
            "Reverts exactly this merge",
        ),
        PostMergeRevertCheck::Pending => lang.text("비교 확인 중", "Comparing"),
        PostMergeRevertCheck::Different => lang.text(
            "이 병합만 되돌리는 내용과 다릅니다",
            "Differs from a plain revert of this merge",
        ),
        PostMergeRevertCheck::Conflict => {
            lang.text("기본 브랜치와 충돌", "Conflicts with the base branch")
        }
        PostMergeRevertCheck::Unknown => lang.text("확인 못 함", "Not confirmed"),
    }
}

pub fn post_merge_human_reason(
    reason: PostMergeHumanReason,
    lang: NaraDisplayLang,
) -> &'static str {
    match reason {
        PostMergeHumanReason::RepoChanged => {
            lang.text("프로젝트의 GitHub 저장소가 바뀌어 이 병합은 더 확인하지 않습니다.", "The project's GitHub repository changed, so this merge is no longer checked.")
        }
        PostMergeHumanReason::PreviousNotGreen => {
            lang.text("되돌리기 PR을 만들지 않았습니다. 바로 전 커밋이 통과였는지 확인되지 않았습니다.", "No revert PR was created. The previous commit could not be confirmed as passing.")
        }
        PostMergeHumanReason::LaterMerge => {
            lang.text("되돌리기 PR을 만들지 않았습니다. 이 병합 뒤 다른 커밋이 들어왔거나 없다고 확인하지 못했습니다.", "No revert PR was created. Other commits landed after this merge, or it could not be ruled out.")
        }
        PostMergeHumanReason::MigrationChanged => {
            lang.text("되돌리기 PR을 만들지 않았습니다. DB 마이그레이션을 바꿨거나 안 바꿨다고 확인하지 못했습니다.", "No revert PR was created. The merge changed a DB migration, or it could not be ruled out.")
        }
        PostMergeHumanReason::ProtectedPath => {
            lang.text("되돌리기 PR을 만들지 않았습니다. 보호 경로를 바꿨거나 안 바꿨다고 확인하지 못했습니다.", "No revert PR was created. The merge changed a protected path, or it could not be ruled out.")
        }
        PostMergeHumanReason::IsRevert => {
            lang.text("되돌리기 PR을 만들지 않았습니다. 이 병합이 이미 되돌리기이거나 아니라고 확인하지 못했습니다.", "No revert PR was created. This merge is already a revert, or it could not be ruled out.")
        }
        PostMergeHumanReason::MultiCommitRebase => {
            lang.text("되돌리기 PR을 만들지 않았습니다. 여러 커밋을 옮긴 rebase 병합일 수 있습니다.", "No revert PR was created. This may be a rebase merge that moved several commits.")
        }
        PostMergeHumanReason::GhUnavailable => {
            lang.text("되돌리기 PR을 만들지 못했습니다. GitHub CLI(gh)가 없거나 되돌리기 명령을 지원하지 않습니다.", "The revert PR could not be created. GitHub CLI (gh) is missing or does not support the revert command.")
        }
        PostMergeHumanReason::GhPermission => {
            lang.text("되돌리기 PR을 만들지 못했습니다. gh 로그인과 저장소 쓰기 권한을 확인하세요.", "The revert PR could not be created. Check your gh sign-in and repository write permission.")
        }
        PostMergeHumanReason::Conflict => {
            lang.text("되돌리기 PR을 만들지 못했습니다. 되돌리면 충돌이 납니다.", "The revert PR could not be created. Reverting causes a conflict.")
        }
        PostMergeHumanReason::CreateFailed => {
            lang.text("되돌리기 PR이 만들어졌는지 확인하지 못했습니다. GitHub에서 직접 확인하세요.", "Could not confirm whether the revert PR was created. Check GitHub directly.")
        }
        PostMergeHumanReason::RevertClosed => {
            lang.text("되돌리기 PR이 닫혔습니다. 다시 열면 이어서 확인합니다.", "The revert PR was closed. Reopen it to continue checking.")
        }
        PostMergeHumanReason::Unknown => lang.text("확인 못 함", "Not confirmed"),
    }
}

pub fn factory_paused_reason(reason: &str, lang: NaraDisplayLang) -> String {
    match reason.trim() {
        "regression" => {
            lang.text("병합 뒤 실패가 확인돼 공장을 멈췄어요. 원인과 되돌리기 PR을 확인한 뒤 다시 시작하세요.", "A failure was confirmed after a merge, so the factory stopped. Check the cause and the revert PR, then resume.")
                .to_string()
        }
        "daily_budget" => lang.text("하루 예산을 다 써서 공장을 멈췄어요.", "The factory stopped because today's budget is used up.").to_string(),
        "daily_budget_required" => lang.text("하루 예산이 설정되지 않아 공장을 멈췄어요.", "The factory stopped because no daily budget is set.").to_string(),
        "failures" => lang.text("연속으로 실패해 공장을 멈췄어요.", "The factory stopped after repeated failures.").to_string(),
        _ => lang.text("일시정지 사유: 확인 못 함", "Pause reason: not confirmed").to_string(),
    }
}

pub fn post_merge_safe_url(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.trim() != raw || raw.chars().any(char::is_control) {
        return None;
    }
    crate::evidence_decision_card::is_safe_evidence_link_url(raw).then(|| raw.to_string())
}

pub fn post_merge_migration_paths_label(paths: Option<&[String]>, lang: NaraDisplayLang) -> String {
    match paths {
        None => lang
            .text(
                "미지정 · 저장소에서 확인",
                "Not set · checked from the repository",
            )
            .to_string(),
        Some([]) => lang.text("없음", "None").to_string(),
        Some(list) => list.join(", "),
    }
}

pub fn format_post_merge_timestamp_local(raw: Option<&str>) -> Option<String> {
    let parsed = chrono::DateTime::parse_from_rfc3339(raw?.trim()).ok()?;
    Some(
        parsed
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryDigestSummary {
    pub day: String,
    pub created_at: String,
    pub shipped_count: usize,
    pub waiting_count: usize,
    pub rejected_count: usize,
    pub total_items: usize,
    pub summary_text: String,
    pub highlights: Vec<String>,
}

pub fn summarize_factory_digest(
    record: &desk_protocol::FactoryDigestRecord,
    lang: NaraDisplayLang,
) -> FactoryDigestSummary {
    let shipped = record
        .digest
        .get("shipped")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let waiting = record
        .digest
        .get("waiting")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let rejected = record
        .digest
        .get("rejected")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let shipped_count = shipped.len();
    let waiting_count = waiting.len();
    let rejected_count = rejected.len();
    let total_items = record
        .digest
        .get("totalItems")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(shipped_count + waiting_count + rejected_count);
    let summary_text = lang_format!(
        lang,
        "완료 {shipped_count}건 · 진행·대기 {waiting_count}건 · 제외·실패 {rejected_count}건 (전체 {total_items}건)",
        "Done {shipped_count} · In progress or waiting {waiting_count} · Excluded or failed {rejected_count} (total {total_items})"
    );
    let mut highlights = Vec::new();
    for (prefix, group) in [
        (lang.text("완료", "Done"), shipped),
        (lang.text("진행", "In progress"), waiting),
        (lang.text("제외", "Excluded"), rejected),
    ] {
        for entry in group {
            if highlights.len() >= 3 {
                break;
            }
            if let Some(title) = entry
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                highlights.push(format!("[{prefix}] {title}"));
            }
        }
        if highlights.len() >= 3 {
            break;
        }
    }
    let day = if record.day.trim().is_empty() {
        record
            .digest
            .get("day")
            .and_then(Value::as_str)
            .unwrap_or(lang.text("날짜 없음", "No date"))
            .to_string()
    } else {
        record.day.clone()
    };
    FactoryDigestSummary {
        day,
        created_at: record.created_at.clone(),
        shipped_count,
        waiting_count,
        rejected_count,
        total_items,
        summary_text,
        highlights,
    }
}

/// Categorized error kind for actionable Factory workbench banners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryErrorKind {
    VisionRequired,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryConflictKind {
    VisionRequired,
    DailyBudgetRequired,
    AutoMergeUnavailable,
    DrainUnavailable,
    FactoryDisabled,
    FactoryLoopNotActive,
    NotDarkFactoryMode,
    HostBootHold,
    GlobalKillSwitchActive,
    ProjectKillSwitchActive,
    RevisionConflict,
    DuplicateItem,
    NoOpenPr,
    LiveRunActive,
    UnconfirmedBuildRun,
    TerminalItem,
    ResumeRequired,
    InvalidTransition,
    SpecChanged,
    SpecNotPending,
    Other,
}

impl FactoryConflictKind {
    pub const fn title(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::VisionRequired => lang.text("비전 문서 필요", "Vision doc required"),
            Self::DailyBudgetRequired => lang.text("일일 예산 필요", "Daily budget required"),
            Self::AutoMergeUnavailable | Self::DrainUnavailable => {
                lang.text("지원하지 않는 설정", "Unsupported setting")
            }
            Self::FactoryDisabled => lang.text("공장 기능 꺼짐", "Factory is off"),
            Self::FactoryLoopNotActive | Self::NotDarkFactoryMode => {
                lang.text("실행 방식 조건 미충족", "Run mode requirement not met")
            }
            Self::HostBootHold | Self::GlobalKillSwitchActive | Self::ProjectKillSwitchActive => {
                lang.text("안전 중지 상태", "Safety stop")
            }
            Self::RevisionConflict => lang.text("동시 변경 충돌", "Conflicting change"),
            Self::DuplicateItem => lang.text("중복 항목", "Duplicate item"),
            Self::NoOpenPr => lang.text("열린 PR 없음", "No open PR"),
            Self::LiveRunActive => lang.text("실행 진행 중", "Run in progress"),
            Self::UnconfirmedBuildRun => lang.text("실행 상태 확인 중", "Checking run status"),
            Self::TerminalItem => lang.text("종료된 항목", "Finished item"),
            Self::ResumeRequired => lang.text("재개 확인 필요", "Resume required"),
            Self::SpecChanged => lang.text("계획 버전 변경", "Plan version changed"),
            Self::InvalidTransition | Self::SpecNotPending | Self::Other => {
                lang.text("요청 상태 충돌", "Request conflicts with the current state")
            }
        }
    }

    pub const fn should_offer_reload(self) -> bool {
        matches!(
            self,
            Self::RevisionConflict
                | Self::UnconfirmedBuildRun
                | Self::InvalidTransition
                | Self::SpecChanged
                | Self::SpecNotPending
                | Self::LiveRunActive
                | Self::Other
        )
    }
}

/// User-facing plain Korean banner error parsed from server or transport errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryBannerError {
    pub kind: FactoryErrorKind,
    pub conflict: Option<FactoryConflictKind>,
    pub message: String,
}

fn classify_409_conflict_code(
    code: &str,
    lang: NaraDisplayLang,
) -> (FactoryErrorKind, FactoryConflictKind, String) {
    match code {
        "vision_required" => (
            FactoryErrorKind::VisionRequired,
            FactoryConflictKind::VisionRequired,
            lang.text("자동 실행 모드를 켜려면 먼저 비전 문서를 작성하고 저장해 주세요.", "Write and save a vision doc before turning on automation.").to_string(),
        ),
        "daily_budget_required" => (
            FactoryErrorKind::General,
            FactoryConflictKind::DailyBudgetRequired,
            lang.text(DAILY_BUDGET_REQUIRED_ERROR_KO, DAILY_BUDGET_REQUIRED_ERROR_EN).to_string(),
        ),
        "auto_merge_unavailable" => (
            FactoryErrorKind::General,
            FactoryConflictKind::AutoMergeUnavailable,
            lang.text("이 공장에서는 자동 머지 기능을 사용할 수 없어요.", "This factory can't use auto-merge.").to_string(),
        ),
        "drain_unavailable" => (
            FactoryErrorKind::General,
            FactoryConflictKind::DrainUnavailable,
            lang.text("진행 중인 작업만 마무리하는 중지 방식은 지원하지 않아요. 즉시 중지를 사용해 주세요.", "Stopping after current work finishes is not supported. Use Stop now instead.")
                .to_string(),
        ),
        "factory_disabled" => (
            FactoryErrorKind::General,
            FactoryConflictKind::FactoryDisabled,
            lang.text("전역 설정에서 자동 개발 공장이 꺼져 있어요. 설정에서 공장 기능을 먼저 켜 주세요.", "The automated factory is off in global settings. Turn it on in Settings first.")
                .to_string(),
        ),
        "factory_loop_not_active" => (
            FactoryErrorKind::General,
            FactoryConflictKind::FactoryLoopNotActive,
            lang.text("실행 방식이 자동 개발 또는 무인 자동 운영일 때만 점검을 실행할 수 있어요.", "Checks can run only in the Automated or Fully autonomous mode.")
                .to_string(),
        ),
        "not_dark_factory_mode" => (
            FactoryErrorKind::General,
            FactoryConflictKind::NotDarkFactoryMode,
            lang.text("할 일 찾기는 무인 자동 운영 모드에서만 실행할 수 있어요.", "Finding work runs only in the Fully autonomous mode.").to_string(),
        ),
        "host_boot_hold" => (
            FactoryErrorKind::General,
            FactoryConflictKind::HostBootHold,
            lang.text("호스트가 안전 대기 상태여서 새 작업을 시작할 수 없어요. 호스트를 먼저 재개해 주세요.", "The host is in safe hold, so new work can't start. Resume the host first.")
                .to_string(),
        ),
        "factory_global_kill_switch_active" => (
            FactoryErrorKind::General,
            FactoryConflictKind::GlobalKillSwitchActive,
            lang.text("전체 공장 긴급 중지가 켜져 있어요. 전체 긴급 중지를 먼저 해제한 뒤 다시 시도해 주세요.", "The emergency stop for all factories is on. Turn it off and try again.")
                .to_string(),
        ),
        "project_kill_switch_active" => (
            FactoryErrorKind::General,
            FactoryConflictKind::ProjectKillSwitchActive,
            lang.text("이 프로젝트의 긴급 중지가 켜져 있어요. 프로젝트 공장을 먼저 재개해 주세요.", "This project's emergency stop is on. Resume the project factory first.")
                .to_string(),
        ),
        "factory_revision_required"
        | "factory_revision_conflict"
        | "factory_item_rev_mismatch"
        | "vision_conflict"
        | "conflict"
        | "revision_conflict" => (
            FactoryErrorKind::General,
            FactoryConflictKind::RevisionConflict,
            lang.text("다른 변경이 먼저 반영되어 요청을 처리하지 못했습니다. 새로고침한 뒤 다시 시도해 주세요.", "Another change was applied first, so the request was not processed. Refresh and try again.")
                .to_string(),
        ),
        "factory_item_work_key_exists" | "factory_item_origin_exists" | "factory_item_exists" => (
            FactoryErrorKind::General,
            FactoryConflictKind::DuplicateItem,
            lang.text("같은 이슈나 작업 키를 가진 항목이 이미 목록에 있어요.", "An item with the same issue or work key is already in the list.").to_string(),
        ),
        "no_open_pr" => (
            FactoryErrorKind::General,
            FactoryConflictKind::NoOpenPr,
            lang.text("열린 PR이 없어 다시 검토할 수 없어요. 다시 구현을 실행해 주세요.", "There is no open PR to review again. Run the build again.").to_string(),
        ),
        "live_run_active" => (
            FactoryErrorKind::General,
            FactoryConflictKind::LiveRunActive,
            lang.text("작업 실행이 아직 진행 중이어서 다시 시도할 수 없어요. 실행이 끝난 뒤 다시 시도해 주세요.", "The work is still running, so it can't be retried. Try again after it finishes.")
                .to_string(),
        ),
        "unconfirmed_build_run" => (
            FactoryErrorKind::General,
            FactoryConflictKind::UnconfirmedBuildRun,
            lang.text("실행 상태를 확인하는 중이어서 아직 다시 시도할 수 없어요. 새로고침한 뒤 다시 시도해 주세요.", "The run status is still being checked, so it can't be retried yet. Refresh and try again.")
                .to_string(),
        ),
        "terminal_factory_item" => (
            FactoryErrorKind::General,
            FactoryConflictKind::TerminalItem,
            lang.text("이미 완료되거나 제외된 항목은 다시 시도할 수 없어요.", "A finished or excluded item can't be retried.").to_string(),
        ),
        "resume_required" => (
            FactoryErrorKind::General,
            FactoryConflictKind::ResumeRequired,
            lang.text("중단 후 사람 확인이 필요한 항목이에요. 먼저 공장을 재개해 주세요.", "This item was stopped and needs a person to check it. Resume the factory first.").to_string(),
        ),
        "invalid_factory_transition" => (
            FactoryErrorKind::General,
            FactoryConflictKind::InvalidTransition,
            lang.text("현재 항목 상태에서는 요청한 작업을 실행할 수 없어요. 목록을 새로고침한 뒤 상태를 확인해 주세요.", "This action isn't available in the item's current state. Refresh the list and check the state.")
                .to_string(),
        ),
        "spec_changed" => (
            FactoryErrorKind::General,
            FactoryConflictKind::SpecChanged,
            lang.text("보고 있던 사이에 작업 계획이 바뀌어 요청을 처리하지 못했어요. 최신 계획을 불러온 뒤 다시 확인해 주세요.", "The work plan changed while you were viewing it, so the request was not processed. Load the latest plan and check again.")
                .to_string(),
        ),
        "spec_not_pending" => (
            FactoryErrorKind::General,
            FactoryConflictKind::SpecNotPending,
            lang.text("승인 대기 중인 구현 계획이 없어 처리할 수 없어요. 새로고침한 뒤 확인해 주세요.", "There is no build plan awaiting approval. Refresh and check.")
                .to_string(),
        ),
        _ => (
            FactoryErrorKind::General,
            FactoryConflictKind::Other,
            lang.text("현재 상태와 충돌해 요청을 처리하지 못했습니다. 상태를 확인하고 새로고침한 뒤 다시 시도해 주세요.", "The request conflicts with the current state. Check the state, refresh, and try again.")
                .to_string(),
        ),
    }
}

fn extract_inline_409_code(lower: &str) -> Option<&str> {
    let rest = lower
        .strip_prefix("409 ")
        .or_else(|| lower.split_once("http error 409:").map(|(_, r)| r))
        .or_else(|| lower.split_once("http error 409 ").map(|(_, r)| r))?;
    let token = rest
        .trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    if !token.is_empty()
        && token
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        Some(token)
    } else {
        None
    }
}

/// Parses raw HTTP/JSON or transport error strings into plain Korean guidance.
pub fn format_factory_error(raw: &str, lang: NaraDisplayLang) -> FactoryBannerError {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let parsed_code = trimmed
        .find('{')
        .and_then(|start| serde_json::from_str::<Value>(&trimmed[start..]).ok())
        .and_then(|json_val| {
            json_val
                .get("error")
                .and_then(|err| err.get("code"))
                .or_else(|| json_val.get("code"))
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
        });

    if parsed_code.as_deref() == Some("vision_required")
        || (parsed_code.is_none()
            && (lower.contains("\"vision_required\"")
                || lower.contains(" vision_required")
                || lower.starts_with("vision_required")
                || lower.contains("vision.md")))
    {
        let (kind, conflict, message) = classify_409_conflict_code("vision_required", lang);
        return FactoryBannerError {
            kind,
            conflict: Some(conflict),
            message,
        };
    }

    let is_non_409_http_error = lower.contains("http error ") && !lower.contains("http error 409");
    if !is_non_409_http_error
        && (parsed_code.as_deref() == Some("daily_budget_required")
            || (parsed_code.is_none()
                && (lower.contains("\"daily_budget_required\"")
                    || lower.contains(" daily_budget_required")
                    || lower.starts_with("daily_budget_required"))))
    {
        let (kind, conflict, message) = classify_409_conflict_code("daily_budget_required", lang);
        return FactoryBannerError {
            kind,
            conflict: Some(conflict),
            message,
        };
    }

    let effective_409_code = parsed_code
        .as_deref()
        .filter(|_| !is_non_409_http_error)
        .or_else(|| extract_inline_409_code(&lower));

    if let Some(code) = effective_409_code {
        let is_known_409_code = !matches!(
            classify_409_conflict_code(code, lang).1,
            FactoryConflictKind::Other
        );
        if is_known_409_code || lower.contains("http error 409") || lower.starts_with("409 ") {
            let (kind, conflict, message) = classify_409_conflict_code(code, lang);
            return FactoryBannerError {
                kind,
                conflict: Some(conflict),
                message,
            };
        }
    }

    if lower.contains("http error 409") {
        let (kind, conflict, message) = classify_409_conflict_code("", lang);
        return FactoryBannerError {
            kind,
            conflict: Some(conflict),
            message,
        };
    }

    if matches!(
        parsed_code.as_deref(),
        Some("not_found" | "project_not_found" | "item_not_found")
    ) || lower.contains("http error 404")
    {
        return FactoryBannerError {
            kind: FactoryErrorKind::General,
            conflict: None,
            message: lang
                .text(
                    "선택한 프로젝트나 작업 항목을 찾지 못했습니다. 새로고침한 뒤 확인해 주세요.",
                    "The selected project or work item was not found. Refresh and check.",
                )
                .to_string(),
        };
    }

    if matches!(parsed_code.as_deref(), Some("unauthorized" | "forbidden"))
        || lower.contains("http error 401")
        || lower.contains("http error 403")
    {
        return FactoryBannerError {
            kind: FactoryErrorKind::General,
            conflict: None,
            message: lang
                .text(
                    "권한이 없어 요청을 처리하지 못했습니다. 연결 상태를 확인해 주세요.",
                    "You don't have permission for this request. Check your connection.",
                )
                .to_string(),
        };
    }

    if matches!(
        parsed_code.as_deref(),
        Some(
            "bad_request"
                | "validation_error"
                | "invalid_argument"
                | "invalid_request"
                | "invalid_retry_mode"
        )
    ) || lower.contains("http error 400")
        || lower.contains("http error 422")
    {
        return FactoryBannerError {
            kind: FactoryErrorKind::General,
            conflict: None,
            message: lang
                .text(
                    "입력한 내용을 처리하지 못했습니다. 필수 항목을 확인한 뒤 다시 시도해 주세요.",
                    "The input could not be processed. Check the required fields and try again.",
                )
                .to_string(),
        };
    }

    if lower.contains("http error 500")
        || lower.contains("http error 502")
        || lower.contains("http error 503")
        || lower.contains("http error 504")
    {
        return FactoryBannerError {
            kind: FactoryErrorKind::General,
            conflict: None,
            message: lang
                .text(
                    "서버에서 요청을 처리하지 못했습니다. 잠시 뒤 다시 시도해 주세요.",
                    "The server could not process the request. Try again shortly.",
                )
                .to_string(),
        };
    }

    if lower.contains("connection refused")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("broken pipe")
        || lower.contains("connect error")
        || lower.contains("error sending request")
        || lower.contains("transport error")
        || lower.contains("network error")
        || lower.contains("failed to connect")
        || lower.contains("dns error")
        || lower.contains("channel closed")
    {
        return FactoryBannerError {
            kind: FactoryErrorKind::General,
            conflict: None,
            message:
                lang.text("로컬 서버에 연결하지 못했습니다. 서버 실행 상태를 확인한 뒤 다시 시도해 주세요.", "Couldn't connect to the local server. Check that it is running and try again.")
                    .to_string(),
        };
    }

    let has_korean = trimmed
        .chars()
        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c));
    let has_ascii_error_prefix = trimmed.split_once(':').is_some_and(|(prefix, _)| {
        let p = prefix.trim();
        !p.is_empty()
            && p.bytes().any(|b| b.is_ascii_alphabetic())
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
    });
    let looks_raw_protocol = lower.contains("http")
        || lower.contains("status")
        || lower.contains("transport")
        || lower.contains("error")
        || trimmed.contains('{')
        || trimmed.contains('}')
        || has_ascii_error_prefix;
    if has_korean && !looks_raw_protocol {
        return FactoryBannerError {
            kind: FactoryErrorKind::General,
            conflict: None,
            message: trimmed.to_string(),
        };
    }

    FactoryBannerError {
        kind: FactoryErrorKind::General,
        conflict: None,
        message: lang
            .text(
                "요청을 처리하지 못했습니다. 잠시 뒤 다시 시도해 주세요.",
                "The request could not be processed. Try again shortly.",
            )
            .to_string(),
    }
}

pub fn merge_vision_starter_template(existing: &str, lang: NaraDisplayLang) -> (String, usize) {
    if existing.trim().is_empty() {
        return (
            lang.text(VISION_STARTER_TEMPLATE, VISION_STARTER_TEMPLATE_EN)
                .to_string(),
            5,
        );
    }
    let summary = analyze_vision_markdown(existing);
    let mut missing = Vec::new();
    if !summary.has_goals {
        missing.push(lang.text(
            "# 목표\n- 이 프로젝트가 해결하려는 핵심 문제와 목표를 적습니다.",
            "# Goals\n- Describe the core problem this project solves and its goals.",
        ));
    }
    if !summary.has_users {
        missing.push(lang.text(
            "# 대상 사용자\n- 이 기능을 실제로 사용하는 대상과 주요 사용 상황을 적습니다.",
            "# Users\n- Describe who uses this feature and in what situations.",
        ));
    }
    if !summary.has_principles {
        missing.push(lang.text(
            "# 원칙\n- 구현할 때 반드시 지켜야 할 설계·운영 원칙을 적습니다.",
            "# Principles\n- List the design and operating principles every change must follow.",
        ));
    }
    if !summary.has_out_of_scope {
        missing.push(lang.text(
            "# 제외 범위\n- 이번 단계에서 자동으로 건드리지 않을 범위를 적습니다.",
            "# Out of scope\n- List what automation must not touch at this stage.",
        ));
    }
    if !summary.has_quality_bar {
        missing.push(lang.text(
            "# 품질 기준\n- 완료 전 반드시 통과해야 할 테스트와 검증 기준을 적습니다.",
            "# Quality bar\n- List the tests and checks that must pass before work is done.",
        ));
    }
    if missing.is_empty() {
        return (existing.to_string(), 0);
    }
    let added = missing.len();
    let merged = format!("{}\n\n{}\n", existing.trim_end(), missing.join("\n\n"));
    (merged, added)
}

pub fn move_cursor_vertical(text: &str, cursor_utf8: usize, delta_lines: isize) -> usize {
    if text.is_empty() || delta_lines == 0 {
        return floor_char_boundary(text, cursor_utf8);
    }
    let clamped = floor_char_boundary(text, cursor_utf8);
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut offset = 0usize;
    for seg in text.split('\n') {
        lines.push((offset, seg));
        offset += seg.len() + 1;
    }
    let mut cur_line = lines.len().saturating_sub(1);
    for (idx, (start, seg)) in lines.iter().enumerate() {
        if clamped >= *start && clamped <= start + seg.len() {
            cur_line = idx;
            break;
        }
    }
    let target_line = if delta_lines < 0 {
        cur_line.saturating_sub(delta_lines.unsigned_abs())
    } else {
        (cur_line + delta_lines as usize).min(lines.len().saturating_sub(1))
    };
    if target_line == cur_line {
        return clamped;
    }
    let (cur_start, cur_seg) = lines[cur_line];
    let col_chars = cur_seg[..(clamped - cur_start).min(cur_seg.len())]
        .chars()
        .count();
    let (dst_start, dst_seg) = lines[target_line];
    let dst_rel = dst_seg
        .char_indices()
        .nth(col_chars)
        .map(|(i, _)| i)
        .unwrap_or(dst_seg.len());
    floor_char_boundary(text, dst_start + dst_rel)
}

pub fn line_start_utf8(text: &str, cursor_utf8: usize) -> usize {
    let clamped = floor_char_boundary(text, cursor_utf8);
    text[..clamped].rfind('\n').map(|idx| idx + 1).unwrap_or(0)
}

pub fn line_end_utf8(text: &str, cursor_utf8: usize) -> usize {
    let clamped = floor_char_boundary(text, cursor_utf8);
    text[clamped..]
        .find('\n')
        .map(|rel| clamped + rel)
        .unwrap_or(text.len())
}

fn prev_char_boundary_utf8(text: &str, cursor_utf8: usize) -> usize {
    let clamped = floor_char_boundary(text, cursor_utf8);
    if clamped == 0 {
        return 0;
    }
    text[..clamped]
        .char_indices()
        .next_back()
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

fn next_char_boundary_utf8(text: &str, cursor_utf8: usize) -> usize {
    let clamped = floor_char_boundary(text, cursor_utf8);
    if clamped >= text.len() {
        return text.len();
    }
    clamped
        + text[clamped..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(0)
}

const MAX_VISION_UNDO_STEPS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct VisionEditSnapshot {
    text: String,
    anchor: usize,
    head: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisionKeyOutcome {
    Ignored,
    Handled,
    SaveRequested,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct VisionEditorState {
    buffer: ComposerBuffer,
    selection_anchor: Option<usize>,
    undo_stack: Vec<VisionEditSnapshot>,
    ime_undo_baseline: Option<VisionEditSnapshot>,
}

impl VisionEditorState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self, value: &str) {
        set_composer(&mut self.buffer, value);
        self.selection_anchor = None;
        self.undo_stack.clear();
        self.ime_undo_baseline = None;
    }

    pub(crate) fn clear(&mut self) {
        self.buffer.clear();
        self.selection_anchor = None;
        self.undo_stack.clear();
        self.ime_undo_baseline = None;
    }

    pub(crate) fn text(&self) -> &str {
        self.buffer.text()
    }

    pub(crate) fn is_composing(&self) -> bool {
        self.buffer.is_composing()
    }

    pub(crate) fn marked_range(&self) -> Option<Range<usize>> {
        self.buffer.marked_range()
    }

    pub(crate) fn caret_utf8(&self) -> usize {
        floor_char_boundary(self.buffer.text(), self.buffer.selected_range().end)
    }

    pub(crate) fn selected_range(&self) -> Range<usize> {
        if let Some(raw_anchor) = self.selection_anchor {
            let text = self.buffer.text();
            let anchor = floor_char_boundary(text, raw_anchor);
            let head = self.caret_utf8();
            return anchor.min(head)..anchor.max(head);
        }
        self.buffer.selected_range()
    }

    pub(crate) fn is_selection_reversed(&self) -> bool {
        self.selection_anchor
            .map(|anchor| floor_char_boundary(self.buffer.text(), anchor))
            .is_some_and(|anchor| anchor > self.caret_utf8())
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let range = self.selected_range();
        let text = self.buffer.text();
        let start = floor_char_boundary(text, range.start);
        let end = floor_char_boundary(text, range.end);
        (start < end).then(|| text[start..end].to_string())
    }

    pub(crate) fn selected_text_range_utf16(&self) -> Range<usize> {
        self.buffer.range_to_utf16(&self.selected_range())
    }

    pub(crate) fn marked_text_range_utf16(&self) -> Option<Range<usize>> {
        self.buffer.marked_text_range_utf16()
    }

    pub(crate) fn text_for_range(
        &self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
    ) -> Option<String> {
        self.buffer.text_for_range(range_utf16, adjusted_range)
    }

    pub(crate) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.buffer.range_to_utf16(range)
    }

    pub(crate) fn set_cursor_utf8(&mut self, byte_offset: usize) {
        self.selection_anchor = None;
        self.buffer.set_cursor_utf8(byte_offset);
    }

    pub(crate) fn select_all(&mut self) {
        self.buffer.select_all();
        let len = self.buffer.text().len();
        self.selection_anchor = (len > 0).then_some(0);
    }

    fn snapshot(&self) -> VisionEditSnapshot {
        let head = self.caret_utf8();
        let anchor = self
            .selection_anchor
            .map(|a| floor_char_boundary(self.buffer.text(), a))
            .unwrap_or(head);
        VisionEditSnapshot {
            text: self.buffer.text().to_string(),
            anchor,
            head,
        }
    }

    fn push_undo_if_changed(&mut self, before: VisionEditSnapshot) {
        if self.buffer.text() == before.text {
            return;
        }
        if self.undo_stack.len() >= MAX_VISION_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(before);
    }

    fn active_selection_utf16(&self) -> Option<Range<usize>> {
        let range = self.selected_range();
        (range.start < range.end).then(|| self.buffer.range_to_utf16(&range))
    }

    pub(crate) fn apply_full_text_edit(&mut self, next_text: &str) {
        if self.buffer.text() == next_text {
            return;
        }
        let before = self
            .ime_undo_baseline
            .take()
            .unwrap_or_else(|| self.snapshot());
        set_composer(&mut self.buffer, next_text);
        self.selection_anchor = None;
        self.push_undo_if_changed(before);
    }

    pub(crate) fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
    ) {
        let before = self
            .ime_undo_baseline
            .take()
            .unwrap_or_else(|| self.snapshot());
        let effective_range = range_utf16.or_else(|| {
            if self.buffer.is_composing() {
                None
            } else {
                self.active_selection_utf16()
            }
        });
        self.buffer.replace_text_in_range(effective_range, new_text);
        self.selection_anchor = None;
        self.push_undo_if_changed(before);
    }

    pub(crate) fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
    ) {
        if !self.buffer.is_composing() {
            self.ime_undo_baseline = Some(self.snapshot());
        }
        let effective_range = range_utf16.or_else(|| {
            if self.buffer.is_composing() {
                None
            } else {
                self.active_selection_utf16()
            }
        });
        self.buffer
            .replace_and_mark_text_in_range(effective_range, new_text, new_selected_range);
        self.selection_anchor = None;
    }

    pub(crate) fn unmark_text(&mut self) {
        self.buffer.unmark_text();
        if let Some(before) = self.ime_undo_baseline.take() {
            self.push_undo_if_changed(before);
        }
    }

    pub(crate) fn backspace(&mut self) -> bool {
        if self.buffer.is_composing() {
            return false;
        }
        let before = self.snapshot();
        if let Some(sel_utf16) = self.active_selection_utf16() {
            self.buffer.replace_text_in_range(Some(sel_utf16), "");
            self.selection_anchor = None;
            self.push_undo_if_changed(before);
            return true;
        }
        let changed = self.buffer.backspace();
        if changed {
            self.selection_anchor = None;
            self.push_undo_if_changed(before);
        }
        changed
    }

    pub(crate) fn delete(&mut self) -> bool {
        if self.buffer.is_composing() {
            return false;
        }
        let before = self.snapshot();
        if let Some(sel_utf16) = self.active_selection_utf16() {
            self.buffer.replace_text_in_range(Some(sel_utf16), "");
            self.selection_anchor = None;
            self.push_undo_if_changed(before);
            return true;
        }
        let changed = self.buffer.delete();
        if changed {
            self.selection_anchor = None;
            self.push_undo_if_changed(before);
        }
        changed
    }

    pub(crate) fn insert_newline(&mut self) {
        if self.buffer.is_composing() {
            return;
        }
        let before = self.snapshot();
        if let Some(sel_utf16) = self.active_selection_utf16() {
            self.buffer.replace_text_in_range(Some(sel_utf16), "\n");
        } else {
            self.buffer.insert_newline();
        }
        self.selection_anchor = None;
        self.push_undo_if_changed(before);
    }

    pub(crate) fn cut_selected(&mut self) -> Option<String> {
        if self.buffer.is_composing() {
            return None;
        }
        let selected = self.selected_text()?;
        self.backspace();
        Some(selected)
    }

    pub(crate) fn undo(&mut self) -> bool {
        if self.buffer.is_composing() {
            return false;
        }
        let Some(snap) = self.undo_stack.pop() else {
            return false;
        };
        set_composer(&mut self.buffer, &snap.text);
        let head = floor_char_boundary(self.buffer.text(), snap.head);
        let anchor = floor_char_boundary(self.buffer.text(), snap.anchor);
        self.buffer.set_cursor_utf8(head);
        self.selection_anchor = (anchor != head).then_some(anchor);
        self.ime_undo_baseline = None;
        true
    }

    fn extend_selection_to(&mut self, target_utf8: usize) {
        let text = self.buffer.text();
        let anchor = self
            .selection_anchor
            .map(|a| floor_char_boundary(text, a))
            .unwrap_or_else(|| self.caret_utf8());
        let head = floor_char_boundary(text, target_utf8);
        self.buffer.set_cursor_utf8(head);
        self.selection_anchor = (anchor != head).then_some(anchor);
    }

    pub(crate) fn handle_keystroke(
        &mut self,
        key: &str,
        primary_mod: bool,
        shift: bool,
    ) -> VisionKeyOutcome {
        if self.buffer.is_composing() {
            return VisionKeyOutcome::Ignored;
        }

        if primary_mod {
            return match key {
                "z" if !shift => {
                    self.undo();
                    VisionKeyOutcome::Handled
                }
                "s" if !shift => VisionKeyOutcome::SaveRequested,
                "a" => {
                    self.select_all();
                    VisionKeyOutcome::Handled
                }
                "left" => {
                    let target = line_start_utf8(self.buffer.text(), self.caret_utf8());
                    if shift {
                        self.extend_selection_to(target);
                    } else {
                        self.set_cursor_utf8(target);
                    }
                    VisionKeyOutcome::Handled
                }
                "right" => {
                    let target = line_end_utf8(self.buffer.text(), self.caret_utf8());
                    if shift {
                        self.extend_selection_to(target);
                    } else {
                        self.set_cursor_utf8(target);
                    }
                    VisionKeyOutcome::Handled
                }
                _ => VisionKeyOutcome::Ignored,
            };
        }

        if shift {
            let head = self.caret_utf8();
            let target = match key {
                "left" => Some(prev_char_boundary_utf8(self.buffer.text(), head)),
                "right" => Some(next_char_boundary_utf8(self.buffer.text(), head)),
                "up" => Some(move_cursor_vertical(self.buffer.text(), head, -1)),
                "down" => Some(move_cursor_vertical(self.buffer.text(), head, 1)),
                "home" => Some(0),
                "end" => Some(self.buffer.text().len()),
                _ => None,
            };
            if let Some(dst) = target {
                self.extend_selection_to(dst);
                return VisionKeyOutcome::Handled;
            }
        }

        match key {
            "backspace" => {
                self.backspace();
                VisionKeyOutcome::Handled
            }
            "delete" => {
                self.delete();
                VisionKeyOutcome::Handled
            }
            "left" => {
                let range = self.selected_range();
                if range.start < range.end {
                    self.set_cursor_utf8(range.start);
                } else {
                    let next = prev_char_boundary_utf8(self.buffer.text(), range.start);
                    self.set_cursor_utf8(next);
                }
                VisionKeyOutcome::Handled
            }
            "right" => {
                let range = self.selected_range();
                if range.start < range.end {
                    self.set_cursor_utf8(range.end);
                } else {
                    let next = next_char_boundary_utf8(self.buffer.text(), range.end);
                    self.set_cursor_utf8(next);
                }
                VisionKeyOutcome::Handled
            }
            "up" => {
                let next = move_cursor_vertical(self.buffer.text(), self.caret_utf8(), -1);
                self.set_cursor_utf8(next);
                VisionKeyOutcome::Handled
            }
            "down" => {
                let next = move_cursor_vertical(self.buffer.text(), self.caret_utf8(), 1);
                self.set_cursor_utf8(next);
                VisionKeyOutcome::Handled
            }
            "home" => {
                self.set_cursor_utf8(0);
                VisionKeyOutcome::Handled
            }
            "end" => {
                let end = self.buffer.text().len();
                self.set_cursor_utf8(end);
                VisionKeyOutcome::Handled
            }
            "enter" => {
                self.insert_newline();
                VisionKeyOutcome::Handled
            }
            _ => VisionKeyOutcome::Ignored,
        }
    }
}

pub(crate) fn is_project_vision_save_in_flight(
    vision_saving: bool,
    active_project_id: Option<&str>,
    in_flight_vision_saves: &HashSet<String>,
) -> bool {
    vision_saving || active_project_id.is_some_and(|pid| in_flight_vision_saves.contains(pid))
}

fn takes_server_vision(preserve_vision: bool, shown: &str, saved: &str, incoming: &str) -> bool {
    !preserve_vision || (shown == saved && incoming != saved)
}

struct VisionReloadCheck<'a> {
    preserve_vision: bool,
    started_while_vision_saving: bool,
    vision_saving: bool,
    is_composing: bool,
    captured_save_gen: u64,
    current_save_gen: u64,
    shown: &'a str,
    saved: &'a str,
    incoming: &'a str,
}

fn should_apply_vision_response(check: VisionReloadCheck<'_>) -> bool {
    !check.started_while_vision_saving
        && !check.vision_saving
        && !check.is_composing
        && check.captured_save_gen == check.current_save_gen
        && takes_server_vision(
            check.preserve_vision,
            check.shown,
            check.saved,
            check.incoming,
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReloadKind {
    Full,
    PreserveVision,
    Event,
}

const VISION_ROOM: usize = crate::composer::DEFAULT_COMPOSER_MAX_BYTES;
const VISION_TOO_LONG: &str = "비전 문서가 이 화면에 다 들어가지 않습니다(최대 256KB). 저장하면 뒷부분이 사라져 저장하지 않았습니다. 문서 파일을 직접 고쳐 주세요.";
const VISION_TOO_LONG_EN: &str = "The vision doc doesn't fit on this screen (256 KB maximum). Saving would drop the end, so it was not saved. Edit the file directly.";
const VISION_CHANGED_ELSEWHERE: &str = "편집하는 동안 다른 곳에서 비전 문서를 바꿨습니다. 아직 저장하지 않았습니다. 새로고침하면 바뀐 글이 보이고, 다시 저장하면 이 화면의 글로 바뀝니다.";
const VISION_CHANGED_ELSEWHERE_EN: &str = "The vision doc changed elsewhere while you were editing. Nothing is saved yet. Refresh to see the changed text, or save again to use the text on this screen.";
const VISION_READ_LATE: &str = "저장된 비전 문서를 이제 읽었습니다. 아직 저장하지 않았습니다. 새로고침하면 저장된 글이 보이고, 다시 저장하면 이 화면의 글로 바뀝니다.";
const VISION_READ_LATE_EN: &str = "The saved vision doc was only just read. Nothing is saved yet. Refresh to see the saved text, or save again to use the text on this screen.";

pub(crate) fn can_start_vision_save(
    loading: bool,
    busy: bool,
    vision_saving: bool,
    is_composing: bool,
) -> bool {
    !loading && !busy && !vision_saving && !is_composing
}

fn should_reload_after_stale_vision_save(
    active_project_id: Option<&str>,
    saved_project_id: &str,
) -> bool {
    active_project_id == Some(saved_project_id)
}

const VISION_CONFLICT_PREVIEW_CHARS: usize = 600;

fn format_vision_conflict_preview(latest: &ProjectVisionResponse, lang: NaraDisplayLang) -> String {
    let text = latest.vision_text();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return lang.text("(비어 있음)", "(empty)").to_string();
    }
    let total = trimmed.chars().count();
    if total <= VISION_CONFLICT_PREVIEW_CHARS {
        return trimmed.to_string();
    }
    let head: String = trimmed
        .chars()
        .take(VISION_CONFLICT_PREVIEW_CHARS)
        .collect();
    lang_format!(
        lang,
        "{head}\n… 외 {}자",
        "{head}\n… {} more characters",
        total - VISION_CONFLICT_PREVIEW_CHARS
    )
}

fn record_vision_conflict(
    conflict: &mut Option<ProjectVisionResponse>,
    latest: ProjectVisionResponse,
) {
    *conflict = Some(latest);
}

fn resolve_vision_conflict_state(
    conflict: &mut Option<ProjectVisionResponse>,
    vision_rev: &mut Option<String>,
    vision_raw: &mut String,
    replace_editor: bool,
) -> Option<String> {
    let latest = conflict.take()?;
    let text = latest.vision_text();
    *vision_rev = latest.rev;
    *vision_raw = text.clone();
    Some(if replace_editor { text } else { String::new() })
}

pub(crate) fn reconcile_vision_save_success(
    current_generation: u64,
    submitted_generation: u64,
    active_project_id: Option<&str>,
    submitted_project_id: &str,
    submitted_text: &str,
    current_editor_text: &str,
    vision_raw: &mut String,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    if current_generation != submitted_generation || active_project_id != Some(submitted_project_id)
    {
        return None;
    }
    *vision_raw = submitted_text.to_string();
    if current_editor_text == submitted_text {
        Some(lang.text("비전 문서를 저장했습니다.", "Vision doc saved."))
    } else {
        Some(lang.text(
            "이전 내용을 저장했습니다. 이어서 수정한 내용을 반영하려면 다시 저장해 주세요.",
            "The earlier text was saved. Save again to include your later edits.",
        ))
    }
}

pub fn factory_control_success(
    action: &str,
    response: &FactoryLoopRecord,
    lang: NaraDisplayLang,
) -> String {
    let executed = response.loop_data.get("executed").and_then(Value::as_bool);
    if matches!(action, "factory/tick" | "factory/scout") && executed == Some(false) {
        let reason = response.loop_data.get("reason").and_then(Value::as_str);
        return match reason {
            Some("no_autonomous_worker_attached") => lang
                .text(
                    "작업자가 연결되지 않아 다음 단계를 실행하지 않았습니다.",
                    "No worker is connected, so the next step did not run.",
                )
                .to_string(),
            Some("gh_unauthenticated") => lang
                .text(
                    "GitHub 인증이 필요해 실행하지 못했습니다.",
                    "GitHub sign-in is required, so it did not run.",
                )
                .to_string(),
            Some("github_repo_not_configured") => lang
                .text(
                    "GitHub 저장소가 연결되지 않아 할 일을 찾지 못했습니다.",
                    "No GitHub repository is connected, so no work was found.",
                )
                .to_string(),
            Some("daily_budget") => lang
                .text(
                    "일일 예산 한도에 도달해 새 작업을 시작하지 않았습니다.",
                    "The daily budget limit was reached, so no new work started.",
                )
                .to_string(),
            Some("failures") => lang
                .text(
                    "연속 실패로 일시정지되어 실행하지 않았습니다.",
                    "It did not run because it is paused after repeated failures.",
                )
                .to_string(),
            Some("regression") => lang
                .text(
                    "기본 브랜치 회귀 감지로 일시정지되어 실행하지 않았습니다.",
                    "It did not run because it is paused after a base branch regression.",
                )
                .to_string(),
            Some("boot_hold") => lang
                .text(
                    "호스트가 안전 대기 상태여서 실행하지 않았습니다.",
                    "It did not run because the host is in safe hold.",
                )
                .to_string(),
            Some("estop") => lang
                .text(
                    "긴급 중지가 켜져 있어 실행하지 않았습니다.",
                    "It did not run because the emergency stop is on.",
                )
                .to_string(),
            _ if action == "factory/scout" => lang
                .text("새로운 할 일을 찾지 못했습니다.", "No new work was found.")
                .to_string(),
            _ => lang
                .text(
                    "요청을 받았지만 실행하지 않았습니다.",
                    "The request was received but nothing ran.",
                )
                .to_string(),
        };
    }
    let queued_count = response
        .loop_data
        .get("queuedCount")
        .and_then(Value::as_u64);
    let executed_count = response
        .loop_data
        .get("executedCount")
        .and_then(Value::as_u64);
    let intaken_count = response
        .loop_data
        .get("intakenQueued")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .saturating_add(
            response
                .loop_data
                .get("intakenIgnored")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        );
    match action {
        "factory/tick" => match (executed_count, queued_count) {
            (Some(exec_n), Some(q_n)) => {
                lang_format!(
                    lang,
                    "다음 단계를 실행했습니다 (실행 {exec_n}건 · 대기 {q_n}건).",
                    "Ran the next step (ran {exec_n} · waiting {q_n})."
                )
            }
            _ => lang
                .text("다음 단계를 실행했습니다.", "Ran the next step.")
                .to_string(),
        },
        "factory/scout" => match (intaken_count, queued_count) {
            (n, Some(q_n)) if n > 0 => {
                lang_format!(
                    lang,
                    "할 일 찾기를 실행했습니다 (가져옴 {n}건 · 대기 {q_n}건).",
                    "Looked for work (added {n} · waiting {q_n})."
                )
            }
            _ => lang
                .text("할 일 찾기를 실행했습니다.", "Looked for work.")
                .to_string(),
        },
        "factory/resume" => lang
            .text("자동 실행을 다시 시작했습니다.", "Automation resumed.")
            .to_string(),
        "kill-switch" => lang
            .text(
                "이 프로젝트의 자동 실행을 정지했습니다.",
                "Automation is stopped for this project.",
            )
            .to_string(),
        _ => lang
            .text("요청을 완료했습니다.", "The request is complete.")
            .to_string(),
    }
}

pub(crate) const INCIDENT_PUBLISH_UNSUPPORTED_NOTICE: &str =
    "외부 발행을 지원하지 않는 서버입니다. 로컬 초안은 계속 관리할 수 있습니다.";
pub(crate) const INCIDENT_PUBLISH_UNSUPPORTED_NOTICE_EN: &str =
    "This server does not support external publishing. You can still manage local drafts.";

fn is_incident_publish_action(action: &str) -> bool {
    matches!(action.trim(), "approve" | "publish")
}

pub(crate) fn is_incident_publish_supported(
    caps: Option<&Capabilities>,
    store: Option<&IncidentsStoreResponse>,
) -> bool {
    is_capability_available(caps, CapabilityId::AfIncidentPublish)
        && store.is_some_and(|s| s.publish_supported)
}

fn apply_incident_connection_reset(
    incidents_store: &mut Option<IncidentsStoreResponse>,
    selected_incident_id: &mut Option<String>,
    busy: &mut bool,
    incident_action_gen: &mut u64,
) {
    *incidents_store = None;
    *selected_incident_id = None;
    *busy = false;
    *incident_action_gen = incident_action_gen.wrapping_add(1);
}

fn should_apply_incident_action_response(current_gen: u64, asked_gen: u64) -> bool {
    current_gen == asked_gen
}

const INCIDENT_TRIAGE_ACTIONS: [(&str, &str, &str); 9] = [
    ("forward-diagnostic", "진단 전달", "Send diagnostics"),
    ("reassign", "담당자 변경", "Change owner"),
    ("merge", "합치기", "Merge"),
    ("split", "나누기", "Split"),
    ("link", "항목 연결", "Link item"),
    ("approve", "승인", "Approve"),
    ("publish", "게시", "Publish"),
    ("tracking", "추적 기록", "Track"),
    ("evaluate-reopen", "재확인 평가", "Recheck"),
];

fn incident_action_label(action: &str, lang: NaraDisplayLang) -> &'static str {
    let trimmed = action.trim();
    if trimmed == "report" {
        return lang.text("초안 등록", "Draft created");
    }
    INCIDENT_TRIAGE_ACTIONS
        .iter()
        .find_map(|&(wire, ko, en)| (wire == trimmed).then_some(lang.text(ko, en)))
        .unwrap_or(lang.text("초안 처리", "Draft action"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FiField {
    AdmitWorkKey,
    AdmitTitle,
    VisionText,
    IncidentSummary,
    IncidentTarget,
    DailyBudgetUsd,
    SpotCheckNote,
    SpecChangesFeedback,
}

fn tab_for_field(field: FiField) -> FactoryIncidentsTab {
    match field {
        FiField::AdmitWorkKey
        | FiField::AdmitTitle
        | FiField::DailyBudgetUsd
        | FiField::SpotCheckNote
        | FiField::SpecChangesFeedback => FactoryIncidentsTab::Factory,
        FiField::VisionText => FactoryIncidentsTab::Vision,
        FiField::IncidentSummary | FiField::IncidentTarget => FactoryIncidentsTab::Incidents,
    }
}

fn normalize_input_text(field: FiField, text: &str) -> String {
    match field {
        FiField::VisionText => text.replace("\r\n", "\n").replace('\r', "\n"),
        FiField::DailyBudgetUsd => text.replace("\r\n", "").replace(['\r', '\n'], ""),
        _ => text.replace("\r\n", " ").replace(['\r', '\n'], " "),
    }
}

/// Summary of parsed Vision markdown sections for live readiness preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VisionSectionSummary {
    pub filled_sections: usize,
    pub total_sections: usize,
    pub has_goals: bool,
    pub has_users: bool,
    pub has_principles: bool,
    pub has_out_of_scope: bool,
    pub has_quality_bar: bool,
    pub protected_globs: Vec<String>,
}

/// Inspects a Vision markdown string to count standard sections and protected globs.
pub fn analyze_vision_markdown(markdown: &str) -> VisionSectionSummary {
    let mut summary = VisionSectionSummary {
        total_sections: 5,
        ..Default::default()
    };
    let mut in_protected = false;
    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim();
            let h_lower = heading.to_ascii_lowercase();
            in_protected = h_lower.contains("protected")
                || heading.contains("보호")
                || heading.contains("수정 금지");
            if in_protected {
                continue;
            }
            if h_lower.contains("out of scope")
                || h_lower.contains("non-goal")
                || h_lower.contains("non goal")
                || heading.contains("제외")
            {
                summary.has_out_of_scope = true;
            } else if h_lower.contains("goal") || heading.contains("목표") {
                summary.has_goals = true;
            } else if h_lower.contains("user") || heading.contains("사용자") {
                summary.has_users = true;
            } else if h_lower.contains("principle") || heading.contains("원칙") {
                summary.has_principles = true;
            } else if h_lower.contains("quality") || heading.contains("품질") {
                summary.has_quality_bar = true;
            }
            continue;
        }
        if in_protected && (trimmed.starts_with("- ") || trimmed.starts_with("* ")) {
            let item = trimmed[2..].trim().trim_matches('`').to_string();
            if !item.is_empty() {
                summary.protected_globs.push(item);
            }
        }
    }
    summary.filled_sections = [
        summary.has_goals,
        summary.has_users,
        summary.has_principles,
        summary.has_out_of_scope,
        summary.has_quality_bar,
    ]
    .into_iter()
    .filter(|&v| v)
    .count();
    summary
}

pub fn format_factory_duration_ms(ms: i64) -> String {
    let clamped = ms.max(0);
    if clamped < 1000 {
        return format!("{clamped}ms");
    }
    let total_secs = clamped / 1000;
    if total_secs < 60 {
        let tenths = (clamped % 1000) / 100;
        return if total_secs < 10 && tenths > 0 {
            format!("{total_secs}.{tenths}s")
        } else {
            format!("{total_secs}s")
        };
    }
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    if mins < 60 {
        return format!("{mins}m {secs}s");
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    format!("{hours}h {rem_mins}m")
}

pub fn factory_stage_badge(stage: &str, lang: NaraDisplayLang) -> (&'static str, StatusTone) {
    match stage.trim().to_ascii_lowercase().as_str() {
        "queued" => (lang.text("대기 중", "Waiting"), StatusTone::Idle),
        "ignored" => (lang.text("무시됨", "Ignored"), StatusTone::Idle),
        "scouting" | "building" | "verifying" => {
            (lang.text("진행 중", "In progress"), StatusTone::Running)
        }
        "watching" => (lang.text("감시 중", "Watching"), StatusTone::Running),
        "reviewing" => (lang.text("검토 중", "In review"), StatusTone::Needs),
        "held" => (lang.text("보류", "On hold"), StatusTone::Needs),
        "merged" | "shipped" => (lang.text("머지됨", "Merged"), StatusTone::Merged),
        "rejected" | "failed" | "reverted" => (
            lang.text("실패·반려", "Failed · rejected"),
            StatusTone::Failed,
        ),
        _ => (lang.text("대기 중", "Waiting"), StatusTone::Idle),
    }
}

pub const FACTORY_WORKER_DETACHED_KO: &str = "작업자 미연결: 켜도 실행되지 않아요";
pub const FACTORY_WORKER_DETACHED_EN: &str =
    "No worker connected: turning this on won't run anything";

pub fn factory_worker_status_line(
    worker: Option<&FactoryWorkerStatus>,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    match worker {
        Some(status) if !status.attached => {
            Some(lang.text(FACTORY_WORKER_DETACHED_KO, FACTORY_WORKER_DETACHED_EN))
        }
        _ => None,
    }
}

pub fn factory_loop_state_badge(
    state: Option<&str>,
    lang: NaraDisplayLang,
) -> (&'static str, StatusTone) {
    match state.map(str::trim) {
        Some("running") => (lang.text("실행 중", "Running"), StatusTone::Running),
        Some("discovering") => (
            lang.text("할 일 찾는 중", "Finding work"),
            StatusTone::Running,
        ),
        Some("building") => (lang.text("구현 중", "Building"), StatusTone::Running),
        Some("verifying") => (lang.text("검증 중", "Verifying"), StatusTone::Running),
        Some("draining") => (
            lang.text("남은 작업 처리 중", "Finishing remaining work"),
            StatusTone::Needs,
        ),
        Some("stopped") => (lang.text("정지됨", "Stopped"), StatusTone::Failed),
        Some("paused") => (lang.text("일시정지", "Paused"), StatusTone::Needs),
        Some("idle") | Some("") | None => (lang.text("대기 중", "Idle"), StatusTone::Idle),
        Some(_) => (lang.text("확인 필요", "Needs a check"), StatusTone::Needs),
    }
}

pub(crate) fn factory_flow_steps(
    raw_loop_state: Option<&str>,
    vision_filled: usize,
    vision_total: usize,
    vision_is_empty: bool,
    lang: NaraDisplayLang,
) -> [NaraFlowStep; 3] {
    let vision_state = if vision_is_empty {
        PartState::Waiting
    } else if vision_filled >= vision_total && vision_total > 0 {
        PartState::Done
    } else {
        PartState::Idle
    };
    let normalized = raw_loop_state.map(|s| s.trim().to_ascii_lowercase());
    let (default_label, default_tone) = factory_loop_state_badge(normalized.as_deref(), lang);
    let (loop_owner, loop_state, verify_owner, verify_state) = match normalized.as_deref() {
        Some("verifying") => (
            lang.text("완료", "Done"),
            PartState::Done,
            lang.text("검증 중", "Verifying"),
            PartState::Running,
        ),
        Some("verified") | Some("done") | Some("completed") => (
            lang.text("완료", "Done"),
            PartState::Done,
            lang.text("완료", "Done"),
            PartState::Done,
        ),
        _ => {
            let state = match default_tone {
                StatusTone::Running => PartState::Running,
                StatusTone::Failed | StatusTone::Refusal => PartState::Failed,
                StatusTone::Needs | StatusTone::Human => PartState::Waiting,
                StatusTone::Done | StatusTone::Merged | StatusTone::Sealed => PartState::Done,
                StatusTone::Idle => PartState::Idle,
            };
            (
                default_label,
                state,
                lang.text("사람", "Person"),
                PartState::Idle,
            )
        }
    };
    [
        NaraFlowStep {
            label: lang.text("비전 문서", "Vision doc").to_string(),
            owner: format!("{vision_filled}/{vision_total}"),
            state: vision_state,
        },
        NaraFlowStep {
            label: lang.text("루프", "Loop").to_string(),
            owner: loop_owner.to_string(),
            state: loop_state,
        },
        NaraFlowStep {
            label: lang.text("검증", "Verify").to_string(),
            owner: verify_owner.to_string(),
            state: verify_state,
        },
    ]
}

/// Maps an incident action string to a Korean status label and [`StatusTone`].
pub fn incident_action_badge(action: &str, lang: NaraDisplayLang) -> (&'static str, StatusTone) {
    match action.trim() {
        "report" => (lang.text("초안 등록", "Draft created"), StatusTone::Needs),
        "forward-diagnostic" => (
            lang.text("진단 전달", "Diagnostics sent"),
            StatusTone::Running,
        ),
        "reassign" => (
            lang.text("담당자 변경", "Owner changed"),
            StatusTone::Running,
        ),
        "merge" => (lang.text("합치기", "Merge"), StatusTone::Needs),
        "split" => (lang.text("나누기", "Split"), StatusTone::Needs),
        "link" => (lang.text("항목 연결", "Item linked"), StatusTone::Running),
        "publish-config" => (lang.text("게시 설정", "Publish settings"), StatusTone::Idle),
        "approve" => (lang.text("승인됨", "Approved"), StatusTone::Done),
        "publish" => (lang.text("게시됨", "Published"), StatusTone::Merged),
        "tracking" => (lang.text("추적 중", "Tracking"), StatusTone::Running),
        "evaluate-reopen" => (lang.text("재확인 평가", "Recheck"), StatusTone::Needs),
        _ => (lang.text("처리 기록", "Action log"), StatusTone::Idle),
    }
}

fn set_composer(buf: &mut ComposerBuffer, value: &str) {
    *buf = ComposerBuffer::new();
    if !value.is_empty() {
        buf.replace_text_in_range(None, value);
    }
}

/// Native GPUI Factory, Vision, and Incidents operations workbench pane.
pub struct FactoryIncidentsPane {
    pub focus_handle: FocusHandle,
    pub display_lang: NaraDisplayLang,
    theme_mode: ThemeMode,
    runtime: Arc<Runtime>,
    client: Option<DeskClient>,
    capabilities: Option<Capabilities>,
    active_project_id: Option<String>,
    active_project_name: Option<String>,
    active_tab: FactoryIncidentsTab,
    factory_state: Option<FactoryProjectState>,
    scorecard: Option<FactoryScorecard>,
    vision_raw: String,
    vision_read: Option<ProjectVisionResponse>,
    vision_rev: Option<String>,
    vision_conflict_latest: Option<ProjectVisionResponse>,
    incidents_store: Option<IncidentsStoreResponse>,
    selected_incident_id: Option<String>,
    selected_draft_detail: Option<Value>,
    draft_detail_id: Option<String>,
    draft_detail_loading: bool,
    draft_detail_error: Option<String>,
    draft_detail_gen: u64,
    incident_action_gen: u64,
    #[cfg(feature = "test-support")]
    stale_incident_responses_dropped: usize,
    confirm_delete_lesson_id: Option<String>,
    lesson_deleting: bool,
    lesson_delete_gen: u64,
    factory_stop: Entity<FactoryStopControl>,
    autonomy_mode: Option<String>,
    factory_limits: Option<Value>,
    has_snapshot_limits: bool,
    read_generation: u64,
    connection_epoch: u64,
    vision_save_generation: u64,
    autonomy_mutation_generation: u64,
    admit_mutation_generation: u64,
    spot_check_generation: u64,
    pub(crate) loading: bool,
    event_loading: bool,
    reload_again: bool,
    busy: bool,
    pub(crate) vision_saving: bool,
    in_flight_vision_saves: HashSet<String>,
    pub(crate) error_message: Option<FactoryBannerError>,
    status_message: Option<String>,
    admit_work_key: ComposerBuffer,
    admit_title: ComposerBuffer,
    pub(crate) vision_editor: VisionEditorState,
    incident_summary: ComposerBuffer,
    incident_target: ComposerBuffer,
    daily_budget_input: ComposerBuffer,
    daily_budget_dirty: bool,
    spot_check_target: Option<(String, String)>,
    spot_check_notice: Option<(String, Result<&'static str, String>)>,
    spot_check_note: ComposerBuffer,
    spec_changes_target: Option<String>,
    spec_changes_notice: Option<(String, String)>,
    spec_changes_feedback: ComposerBuffer,
    active_field: Option<FiField>,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; 8],
    field_caret_pos: [Option<Point<Pixels>>; 8],
    field_single_lines: [Option<ShapedLine>; 8],
    field_scroll_x: [Pixels; 8],
    vision_wrapped_lines: Vec<WrappedLine>,
    vision_text_origin: Option<Point<Pixels>>,
    main_scroll: ScrollHandle,
    pub(crate) layout_probe: Option<ChildLayoutProbe>,
}

fn resolve_draft_detail_outcome(
    res: Result<Value, (Option<u16>, String)>,
    lang: NaraDisplayLang,
) -> (Option<Value>, Option<String>) {
    match res {
        Ok(detail) => (Some(detail), None),
        Err((Some(404), _)) => (
            None,
            Some(
                lang.text(
                    "저장된 초안 상세 정보가 없습니다.",
                    "There are no saved details for this draft.",
                )
                .to_string(),
            ),
        ),
        Err((Some(400), _)) => (
            None,
            Some(
                lang.text(
                    "올바르지 않은 장애 초안 식별자입니다.",
                    "The incident draft ID is not valid.",
                )
                .to_string(),
            ),
        ),
        Err((_, err)) => (None, Some(err)),
    }
}

pub const SPEC_CHANGES_FEEDBACK_MAX_CHARS: usize = 4_000;

pub fn validate_spec_changes_feedback(raw: &str, lang: NaraDisplayLang) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(lang
            .text(
                "수정 요청 사유를 입력해 주세요.",
                "Enter a reason for the change request.",
            )
            .to_string());
    }
    if raw.chars().count() > SPEC_CHANGES_FEEDBACK_MAX_CHARS {
        return Err(lang
            .text(
                "수정 요청 사유는 4,000자 이하로 입력해 주세요.",
                "Keep the change request reason to 4,000 characters or fewer.",
            )
            .to_string());
    }
    Ok(trimmed.to_string())
}

fn validate_spot_check_problem_note(raw: &str, lang: NaraDisplayLang) -> Result<String, String> {
    if normalize_spot_check_note(Some(raw)).is_none() {
        return Err(lang
            .text(
                "발견한 문제를 입력해 주세요.",
                "Describe the problem you found.",
            )
            .to_string());
    }
    match SpotCheckVerdict::Problem.validated_note(Some(raw)) {
        Ok(Some(text)) => Ok(text.to_owned()),
        Ok(None) => Err(lang
            .text(
                "발견한 문제를 입력해 주세요.",
                "Describe the problem you found.",
            )
            .to_string()),
        Err(_) => Err(lang_format!(
            lang,
            "문제 설명은 {SPOT_CHECK_NOTE_MAX}자 이하로 입력해 주세요.",
            "Keep the problem description to {SPOT_CHECK_NOTE_MAX} characters or fewer."
        )),
    }
}

impl FactoryIncidentsPane {
    pub(crate) fn new(
        cx: &mut Context<Self>,
        runtime: Arc<Runtime>,
        factory_stop: Entity<FactoryStopControl>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            display_lang: NaraDisplayLang::Ko,
            theme_mode: ThemeMode::Dark,
            runtime,
            client: None,
            capabilities: None,
            active_project_id: None,
            active_project_name: None,
            active_tab: FactoryIncidentsTab::Factory,
            factory_state: None,
            scorecard: None,
            vision_raw: String::new(),
            vision_read: None,
            vision_rev: None,
            vision_conflict_latest: None,
            incidents_store: None,
            selected_incident_id: None,
            selected_draft_detail: None,
            draft_detail_id: None,
            draft_detail_loading: false,
            draft_detail_error: None,
            draft_detail_gen: 0,
            incident_action_gen: 0,
            #[cfg(feature = "test-support")]
            stale_incident_responses_dropped: 0,
            confirm_delete_lesson_id: None,
            lesson_deleting: false,
            lesson_delete_gen: 0,
            factory_stop,
            autonomy_mode: None,
            factory_limits: None,
            has_snapshot_limits: false,
            read_generation: 0,
            connection_epoch: 0,
            vision_save_generation: 0,
            autonomy_mutation_generation: 0,
            admit_mutation_generation: 0,
            spot_check_generation: 0,
            loading: false,
            event_loading: false,
            reload_again: false,
            busy: false,
            vision_saving: false,
            in_flight_vision_saves: HashSet::new(),
            error_message: None,
            status_message: None,
            admit_work_key: ComposerBuffer::new(),
            admit_title: ComposerBuffer::new(),
            vision_editor: VisionEditorState::new(),
            incident_summary: ComposerBuffer::new(),
            incident_target: ComposerBuffer::new(),
            daily_budget_input: ComposerBuffer::new(),
            daily_budget_dirty: false,
            spot_check_target: None,
            spot_check_notice: None,
            spot_check_note: ComposerBuffer::new(),
            spec_changes_target: None,
            spec_changes_notice: None,
            spec_changes_feedback: ComposerBuffer::new(),
            active_field: None,
            cursor_blink: CursorBlink::default(),
            field_bounds: [None; 8],
            field_caret_pos: [None; 8],
            field_single_lines: [const { None }; 8],
            field_scroll_x: [Pixels::ZERO; 8],
            vision_wrapped_lines: Vec::new(),
            vision_text_origin: None,
            main_scroll: ScrollHandle::new(),
            layout_probe: None,
        }
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        probe_div_children(self.layout_probe.as_ref(), tag, el)
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.capabilities != capabilities {
            self.capabilities = capabilities;
            cx.notify();
        }
    }

    pub fn incident_publish_supported(&self) -> bool {
        is_incident_publish_supported(self.capabilities.as_ref(), self.incidents_store.as_ref())
    }

    pub fn post_merge_watch_available(&self) -> bool {
        is_capability_available(
            self.capabilities.as_ref(),
            CapabilityId::FactoryRegressionWatch,
        )
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn has_client(&self) -> bool {
        self.client.is_some()
    }

    #[cfg(feature = "test-support")]
    pub fn stale_incident_responses_dropped(&self) -> usize {
        self.stale_incident_responses_dropped
    }

    fn clear_incident_connection_state(&mut self) {
        apply_incident_connection_reset(
            &mut self.incidents_store,
            &mut self.selected_incident_id,
            &mut self.busy,
            &mut self.incident_action_gen,
        );
        self.clear_draft_detail();
    }

    pub fn reset_for_connection_change(&mut self, cx: &mut Context<Self>) {
        self.capabilities = None;
        self.client = None;
        self.clear_incident_connection_state();
        self.read_generation = self.read_generation.wrapping_add(1);
        self.loading = false;
        cx.notify();
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            self.factory_stop.update(cx, |ctrl, cx| {
                ctrl.theme_mode = mode;
                cx.notify();
            });
            cx.notify();
        }
    }

    pub fn set_tab(&mut self, tab: FactoryIncidentsTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            self.active_field = None;
            self.error_message = None;
            self.status_message = None;
            cx.notify();
        }
    }

    pub fn active_tab(&self) -> FactoryIncidentsTab {
        self.active_tab
    }

    fn active_field_for_current_tab(&self) -> Option<FiField> {
        self.active_field
            .filter(|&field| tab_for_field(field) == self.active_tab)
    }

    pub fn record_error(&mut self, raw: &str, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        self.error_message = Some(format_factory_error(raw, lang));
        self.status_message = None;
        cx.notify();
    }

    pub fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.error_message.is_some() {
            self.error_message = None;
            cx.notify();
        }
    }

    pub fn clear_status(&mut self, cx: &mut Context<Self>) {
        if self.status_message.is_some() {
            self.status_message = None;
            cx.notify();
        }
    }

    pub fn error_banner(&self) -> Option<&FactoryBannerError> {
        self.error_message.as_ref()
    }

    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    pub fn factory_state(&self) -> Option<&FactoryProjectState> {
        self.factory_state.as_ref()
    }

    pub fn vision_text(&self) -> &str {
        self.vision_editor.text()
    }

    pub fn apply_vision_template(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let was_empty = self.vision_text().trim().is_empty();
        let (merged, added) = merge_vision_starter_template(self.vision_text(), lang);
        if added == 0 {
            self.error_message = None;
            self.status_message = Some(
                lang.text(
                    "권장 항목 5개가 이미 모두 작성되어 있습니다.",
                    "All 5 recommended sections are already filled in.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        self.vision_editor.apply_full_text_edit(&merged);
        self.error_message = None;
        self.status_message = Some(if was_empty {
            lang.text(
                "기본 템플릿을 채웠습니다. 내용을 수정한 뒤 '비전 저장'을 눌러 주세요.",
                "The starter template was added. Edit it, then press Save vision.",
            )
            .to_string()
        } else {
            lang_format!(
                lang,
                "기존 내용을 유지한 채 빠진 권장 항목 {added}개를 추가했습니다. 확인 후 '비전 저장'을 눌러 주세요.",
                "Added {added} missing recommended sections and kept your text. Check it, then press Save vision."
            )
        });
        cx.notify();
    }

    pub fn open_vision_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = FactoryIncidentsTab::Vision;
        self.error_message = None;
        self.status_message = None;
        self.focus_field(FiField::VisionText, window, cx);
    }

    fn clear_project_state(&mut self) {
        self.vision_raw.clear();
        self.vision_read = None;
        self.vision_rev = None;
        self.vision_conflict_latest = None;
        self.vision_editor.clear();
        self.vision_saving = false;
        self.vision_save_generation = self.vision_save_generation.wrapping_add(1);
        self.autonomy_mutation_generation = self.autonomy_mutation_generation.wrapping_add(1);
        self.admit_mutation_generation = self.admit_mutation_generation.wrapping_add(1);
        self.spot_check_generation = self.spot_check_generation.wrapping_add(1);
        self.busy = false;
        self.factory_limits = None;
        self.has_snapshot_limits = false;
        self.daily_budget_input.clear();
        self.confirm_delete_lesson_id = None;
        self.lesson_deleting = false;
        self.lesson_delete_gen = self.lesson_delete_gen.wrapping_add(1);
        self.clear_draft_detail();
        self.incident_action_gen = self.incident_action_gen.wrapping_add(1);
        self.daily_budget_dirty = false;
        self.clear_spot_check_note();
        self.spot_check_notice = None;
        self.clear_spec_changes_feedback();
        self.spec_changes_notice = None;
        self.active_field = None;
        self.error_message = None;
        self.status_message = None;
        self.factory_state = None;
        self.scorecard = None;
    }

    fn invalidate_client_state(&mut self) {
        self.client = None;
        self.connection_epoch = self.connection_epoch.wrapping_add(1);
        self.read_generation = self.read_generation.wrapping_add(1);
        self.vision_save_generation = self.vision_save_generation.wrapping_add(1);
        self.autonomy_mutation_generation = self.autonomy_mutation_generation.wrapping_add(1);
        self.admit_mutation_generation = self.admit_mutation_generation.wrapping_add(1);
        self.spot_check_generation = self.spot_check_generation.wrapping_add(1);
        self.lesson_delete_gen = self.lesson_delete_gen.wrapping_add(1);
        self.incident_action_gen = self.incident_action_gen.wrapping_add(1);
        self.draft_detail_gen = self.draft_detail_gen.wrapping_add(1);
        self.loading = false;
        self.event_loading = false;
        self.reload_again = false;
        self.busy = false;
        self.vision_saving = false;
        self.lesson_deleting = false;
        self.draft_detail_loading = false;
        self.in_flight_vision_saves.clear();
    }

    pub fn invalidate_connection(&mut self, cx: &mut Context<Self>) {
        self.invalidate_client_state();
        cx.notify();
    }

    pub fn reset_connection(&mut self, cx: &mut Context<Self>) {
        self.invalidate_client_state();
        self.incidents_store = None;
        self.selected_incident_id = None;
        self.autonomy_mode = None;
        self.clear_project_state();
        cx.notify();
    }

    pub fn set_client(&mut self, client: Option<DeskClient>, reload: bool, cx: &mut Context<Self>) {
        let was_missing = self.client.is_none();
        self.client = client;
        if reload && self.client.is_some() && was_missing {
            self.reload_preserving_vision(cx);
        } else {
            cx.notify();
        }
    }

    pub fn set_context(
        &mut self,
        client: Option<DeskClient>,
        project_id: Option<String>,
        project_name: Option<String>,
        autonomy_mode: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.active_project_id != project_id {
            self.clear_project_state();
        } else {
            self.factory_state = None;
            self.scorecard = None;
        }
        let server_changed = self.client.as_ref().map(|c| c.config().base_url())
            != client.as_ref().map(|c| c.config().base_url());
        if self.client.is_some() && server_changed {
            self.clear_incident_connection_state();
        }
        self.autonomy_mode = autonomy_mode.map(str::to_owned);
        self.client = client;
        self.active_project_id = project_id;
        self.active_project_name = project_name;
        self.reload(cx);
    }

    pub fn sync_project_context(
        &mut self,
        project_id: Option<String>,
        project_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let project_changed = self.active_project_id != project_id;
        let name_changed = self.active_project_name != project_name;
        if !project_changed && !name_changed {
            return;
        }
        if project_changed {
            self.clear_project_state();
        }
        self.active_project_id = project_id;
        self.active_project_name = project_name;
        if project_changed {
            self.reload(cx);
        } else {
            cx.notify();
        }
    }

    pub fn sync_snapshot_autonomy(
        &mut self,
        autonomy_mode: Option<&str>,
        factory_limits: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if let Some(mode) = autonomy_mode
            && self.autonomy_mode.as_deref() != Some(mode)
        {
            self.autonomy_mode = Some(mode.to_owned());
            changed = true;
        }
        if !self.has_snapshot_limits || self.factory_limits != factory_limits {
            self.factory_limits = factory_limits;
            self.has_snapshot_limits = true;
            if !self.daily_budget_dirty {
                let formatted = format_daily_budget_input(self.saved_daily_budget_usd());
                if self.daily_budget_input.text() != formatted {
                    set_composer(&mut self.daily_budget_input, &formatted);
                }
            }
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    pub fn daily_budget_input_text(&self) -> &str {
        self.daily_budget_input.text()
    }

    pub fn saved_daily_budget_usd(&self) -> Option<f64> {
        saved_daily_budget_usd(self.effective_factory_limits())
    }

    pub fn active_loop_record(&self) -> Option<&FactoryLoopRecord> {
        self.factory_state.as_ref().and_then(|s| {
            s.loop_state
                .as_ref()
                .filter(|l| l.project_id == s.project_id)
        })
    }

    pub fn spend_today_usd(&self) -> Option<f64> {
        if self.factory_state.as_ref()?.start_throttle.is_some() {
            return None;
        }
        self.active_loop_record()
            .and_then(FactoryLoopRecord::spend_today_usd)
    }

    pub fn spend_today_summary(&self) -> Option<String> {
        let lang = self.display_lang;
        if self.factory_state.as_ref()?.start_throttle.is_some() {
            return Some(
                lang.text(
                    "오늘 사용 · 비용 미확인",
                    "Spent today · cost not confirmed",
                )
                .to_string(),
            );
        }
        format_daily_spend_summary(self.spend_today_usd(), self.saved_daily_budget_usd(), lang)
    }

    pub fn is_daily_budget_exceeded(&self) -> bool {
        let paused_for_budget = self
            .active_loop_record()
            .and_then(FactoryLoopRecord::paused_reason)
            == Some("daily_budget");
        let spend_exceeded = match (self.spend_today_usd(), self.saved_daily_budget_usd()) {
            (Some(spend), Some(limit)) => spend >= limit,
            _ => false,
        };
        paused_for_budget || spend_exceeded
    }

    fn effective_factory_limits(&self) -> Option<&Value> {
        if self.has_snapshot_limits || self.factory_limits.is_some() {
            return self.factory_limits.as_ref();
        }
        self.factory_state
            .as_ref()
            .and_then(|s| s.loop_state.as_ref())
            .and_then(|l| l.loop_data.get("limits"))
            .filter(|v| v.is_object())
    }

    fn resolved_autonomy_mode(&self) -> Option<FactoryAutonomyMode> {
        self.autonomy_mode
            .as_deref()
            .and_then(FactoryAutonomyMode::parse)
            .or_else(|| {
                self.factory_state
                    .as_ref()
                    .and_then(|s| s.loop_state.as_ref())
                    .and_then(|l| l.loop_data.get("mode"))
                    .and_then(Value::as_str)
                    .and_then(FactoryAutonomyMode::parse)
            })
    }

    fn has_loaded_limits_context(&self) -> bool {
        self.has_snapshot_limits || self.factory_limits.is_some() || self.factory_state.is_some()
    }

    pub fn incident_entries(&self) -> Vec<IncidentRecordEntry> {
        self.incidents_store
            .as_ref()
            .map(IncidentsStoreResponse::merged_records)
            .unwrap_or_default()
    }

    pub fn selected_incident_id(&self) -> Option<&str> {
        self.selected_incident_id.as_deref()
    }

    pub fn incident_row_summary_text(entry: &IncidentRecordEntry, lang: NaraDisplayLang) -> String {
        let summary = entry
            .resolved_summary()
            .unwrap_or(lang.text("요약 없음", "No summary"));
        match entry.resolved_target() {
            Some(target) if target != summary => format!("{summary} · {target}"),
            _ => summary.to_string(),
        }
    }

    /// Seeds fixture state for deterministic layout and unit tests.
    #[allow(dead_code)]
    pub fn seed_fixtures(
        &mut self,
        factory_state: Option<FactoryProjectState>,
        scorecard: Option<FactoryScorecard>,
        vision: &str,
        incidents: Option<IncidentsStoreResponse>,
    ) {
        self.factory_state = factory_state;
        self.scorecard = scorecard;
        self.vision_raw = vision.to_string();
        self.vision_read = Some(ProjectVisionResponse::default());
        self.vision_editor.reset(vision);
        self.selected_incident_id = incidents
            .as_ref()
            .and_then(|s| s.merged_records().into_iter().next().map(|r| r.id));
        self.incidents_store = incidents;
        if !self.has_snapshot_limits && !self.daily_budget_dirty {
            let formatted = format_daily_budget_input(self.saved_daily_budget_usd());
            set_composer(&mut self.daily_budget_input, &formatted);
        }
    }

    fn clear_draft_detail(&mut self) {
        self.draft_detail_gen = self.draft_detail_gen.wrapping_add(1);
        self.selected_draft_detail = None;
        self.draft_detail_id = None;
        self.draft_detail_loading = false;
        self.draft_detail_error = None;
    }

    fn delete_factory_lesson(&mut self, lesson_id: String, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.lesson_deleting {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.error_message = Some(FactoryBannerError {
                kind: FactoryErrorKind::General,
                conflict: None,
                message: lang
                    .text(
                        "Nara 서버에 연결되지 않았습니다.",
                        "Not connected to the Nara server.",
                    )
                    .to_string(),
            });
            cx.notify();
            return;
        };
        let Some(project_id) = self.active_project_id.clone() else {
            self.error_message = Some(FactoryBannerError {
                kind: FactoryErrorKind::General,
                conflict: None,
                message: lang
                    .text("프로젝트를 선택해 주세요.", "Select a project.")
                    .to_string(),
            });
            cx.notify();
            return;
        };
        self.lesson_deleting = true;
        self.lesson_delete_gen = self.lesson_delete_gen.wrapping_add(1);
        let delete_gen = self.lesson_delete_gen;
        self.error_message = None;
        let expected_project = project_id.clone();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .delete_factory_lesson(&project_id, &lesson_id)
                .await
                .map(|val| val.get("ok").and_then(Value::as_bool) == Some(true))
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.lesson_delete_gen != delete_gen
                        || pane.active_project_id.as_deref() != Some(expected_project.as_str())
                    {
                        return;
                    }
                    pane.lesson_deleting = false;
                    pane.confirm_delete_lesson_id = None;
                    match res {
                        Ok(true) => {
                            pane.status_message = Some(
                                pane.display_lang
                                    .text("교훈을 삭제했습니다.", "Lesson deleted.")
                                    .to_string(),
                            );
                            pane.reload(cx);
                        }
                        Ok(false) => {
                            pane.error_message = Some(FactoryBannerError {
                                kind: FactoryErrorKind::General,
                                conflict: None,
                                message: pane
                                    .display_lang
                                    .text(
                                        "교훈이 삭제되지 않았습니다. 목록을 다시 확인해 주세요.",
                                        "The lesson was not deleted. Check the list again.",
                                    )
                                    .to_string(),
                            });
                        }
                        Err(err) => {
                            pane.error_message = Some(FactoryBannerError {
                                kind: FactoryErrorKind::General,
                                conflict: None,
                                message: err,
                            });
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn apply_draft_detail_result(
        &mut self,
        req_gen: u64,
        expected_id: &str,
        res: Result<Value, (Option<u16>, String)>,
    ) -> bool {
        let lang = self.display_lang;
        if self.draft_detail_gen != req_gen {
            return false;
        }
        self.draft_detail_loading = false;
        if self.selected_incident_id.as_deref() != Some(expected_id) {
            return true;
        }
        let (detail, err) = resolve_draft_detail_outcome(res, lang);
        self.selected_draft_detail = detail;
        self.draft_detail_id = Some(expected_id.to_string());
        self.draft_detail_error = err;
        true
    }

    fn load_incident_draft_detail(&mut self, draft_id: String, cx: &mut Context<Self>) {
        self.selected_incident_id = Some(draft_id.clone());
        self.clear_draft_detail();
        let Some(client) = self.client.clone() else {
            cx.notify();
            return;
        };
        let req_gen = self.draft_detail_gen;
        let expected_id = draft_id.clone();
        self.draft_detail_id = Some(draft_id.clone());
        self.draft_detail_loading = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client.get_incident_draft(&draft_id).await.map_err(|err| {
                let status = match &err {
                    desk_protocol::DeskError::HttpStatus { status, .. } => Some(*status),
                    _ => None,
                };
                (status, err.to_string())
            });
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.apply_draft_detail_result(req_gen, &expected_id, res) {
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn render_factory_lessons_section(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let lang = self.display_lang;
        let lessons: &[FactoryLessonRecord] = self
            .factory_state
            .as_ref()
            .map(|s| s.lessons.as_slice())
            .unwrap_or(&[]);
        let mut section = div()
            .id("fi-lessons-section")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(lang_format!(
                        lang,
                        "누적 교훈 ({})",
                        "Lessons ({})",
                        lessons.len()
                    )),
            );
        if lessons.is_empty() {
            return section.child(
                div()
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("저장된 공장 교훈이 없습니다.", "No factory lessons saved.")),
            );
        }
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        for (ix, lesson) in lessons.iter().enumerate() {
            let lid = lesson.id.clone();
            let confirming = self.confirm_delete_lesson_id.as_deref() == Some(lesson.id.as_str());
            let summary = lesson
                .lesson
                .get("summary")
                .or_else(|| lesson.lesson.get("text"))
                .or_else(|| lesson.lesson.get("message"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    if lesson.key.is_empty() {
                        lesson.id.clone()
                    } else {
                        lesson.key.clone()
                    }
                });
            let lid_confirm = lid.clone();
            let lid_exec = lid.clone();
            section = section.child(
                div()
                    .id(("fi-lesson-row", ix))
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(summary),
                            )
                            .child(
                                render_mono_caption(palette)
                                    .child(format!("{} · {}", lesson.key, lesson.last_seen_at)),
                            ),
                    )
                    .child(if confirming {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id(("fi-lesson-del-confirm", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(danger_fg)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_factory_lesson(lid_exec.clone(), cx);
                                    }))
                                    .child(if self.lesson_deleting {
                                        lang.text("삭제 중…", "Deleting…")
                                    } else {
                                        lang.text("확인 삭제", "Confirm delete")
                                    }),
                            )
                            .child(
                                render_secondary_button(
                                    ("fi-lesson-del-cancel", ix),
                                    lang.text("취소", "Cancel"),
                                    palette,
                                )
                                .rounded(px(radius::SM))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.confirm_delete_lesson_id = None;
                                        cx.notify();
                                    },
                                )),
                            )
                    } else {
                        div().child(
                            render_secondary_button(
                                ("fi-lesson-del", ix),
                                lang.text("삭제", "Delete"),
                                palette,
                            )
                            .rounded(px(radius::SM))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.confirm_delete_lesson_id = Some(lid_confirm.clone());
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            );
        }
        section
    }

    pub(crate) fn reload_for_change(&mut self, project_id: &str, cx: &mut Context<Self>) {
        if self.active_project_id.as_deref() != Some(project_id) {
            return;
        }
        if self.loading || self.event_loading {
            self.reload_again = true;
        } else {
            self.load(ReloadKind::Event, cx);
        }
    }

    fn show_vision(&mut self, saved: &str) {
        self.vision_editor.reset(saved);
        self.vision_raw = self.vision_text().to_string();
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.vision_saving {
            let saved = std::mem::take(&mut self.vision_raw);
            self.show_vision(&saved);
        }
        self.load(ReloadKind::Full, cx);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn factory_work_keys(&self) -> Option<Vec<String>> {
        let state = self.factory_state.as_ref()?;
        Some(
            state
                .items
                .iter()
                .chain(&state.held)
                .map(|row| row.work_key.clone())
                .collect(),
        )
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn factory_item_stage(&self, work_key: &str) -> Option<String> {
        let state = self.factory_state.as_ref()?;
        state
            .items
            .iter()
            .chain(&state.held)
            .find(|row| row.work_key == work_key)
            .map(|row| row.stage.clone())
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn factory_loop_state(&self) -> Option<String> {
        self.factory_state
            .as_ref()?
            .loop_state
            .as_ref()
            .map(|record| record.state.clone())
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(ReloadKind::PreserveVision, cx);
    }

    pub fn reload_preserving_vision(&mut self, cx: &mut Context<Self>) {
        self.load(ReloadKind::PreserveVision, cx);
    }

    fn load(&mut self, kind: ReloadKind, cx: &mut Context<Self>) {
        let from_event = kind == ReloadKind::Event;
        let preserve_vision = kind != ReloadKind::Full;
        self.read_generation = self.read_generation.wrapping_add(1);
        let generation = self.read_generation;
        self.reload_again = false;
        let Some(client) = self.client.clone() else {
            self.loading = false;
            self.event_loading = false;
            return;
        };
        let pid = self.active_project_id.clone();
        let conn_epoch = self.connection_epoch;
        let vision_save_gen = self.vision_save_generation;
        let started_while_vision_saving = self.is_active_project_vision_saving();
        if from_event {
            self.loading = false;
            self.event_loading = true;
        } else {
            self.loading = true;
            self.event_loading = false;
            self.error_message = None;
        }
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let (incidents, project_bundle) = tokio::join!(client.get_incidents_store(), async {
                match pid.as_deref() {
                    Some(project_id) => {
                        let (factory, scorecard, vision) = tokio::join!(
                            client.get_factory_state(project_id),
                            client.get_factory_scorecard(project_id, 30),
                            client.get_project_vision(project_id),
                        );
                        Some((factory, scorecard, vision))
                    }
                    None => None,
                }
            });
            let _ = tx.send((incidents, project_bundle)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((incidents, project_bundle)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.connection_epoch != conn_epoch || pane.read_generation != generation {
                        return;
                    }
                    pane.loading = false;
                    pane.event_loading = false;
                    match incidents {
                        Ok(store) => {
                            let merged = store.merged_records();
                            let keep_selected = pane
                                .selected_incident_id
                                .as_deref()
                                .is_some_and(|sel| merged.iter().any(|r| r.id == sel));
                            if !keep_selected {
                                pane.selected_incident_id = merged.into_iter().next().map(|r| r.id);
                            }
                            pane.incidents_store = Some(store);
                            pane.refresh_draft_detail(cx);
                        }
                        Err(err) => {
                            if !from_event {
                                pane.record_error(&err.to_string(), cx);
                            }
                        }
                    }
                    if let Some((factory_res, sc_res, vision_res)) = project_bundle {
                        match factory_res {
                            Ok(st)
                                if Some(st.project_id.as_str())
                                    == pane.active_project_id.as_deref() =>
                            {
                                if let Some((id, at)) = &pane.spot_check_target
                                    && !st.items.iter().any(|row| {
                                        row.id == *id
                                            && row.pending_spot_check_at() == Some(at.as_str())
                                    })
                                {
                                    pane.clear_spot_check_note();
                                }
                                if let Some(id) = &pane.spec_changes_target
                                    && !st.items.iter().any(|row| {
                                        row.id == *id
                                            && row.stage == "building"
                                            && row
                                                .spec_approval()
                                                .is_some_and(|s| s.state == "pending")
                                    })
                                {
                                    pane.clear_spec_changes_feedback();
                                    pane.spec_changes_notice = None;
                                }
                                pane.factory_state = Some(st);
                                if !pane.has_snapshot_limits && !pane.daily_budget_dirty {
                                    let formatted =
                                        format_daily_budget_input(pane.saved_daily_budget_usd());
                                    if pane.daily_budget_input.text() != formatted {
                                        set_composer(&mut pane.daily_budget_input, &formatted);
                                    }
                                }
                            }
                            Ok(_) => {
                                if !from_event {
                                    pane.factory_state = None;
                                }
                            }
                            Err(err) => {
                                if !from_event {
                                    pane.factory_state = None;
                                    pane.record_error(&err.to_string(), cx);
                                }
                            }
                        }
                        if let Ok(sc) = sc_res {
                            pane.scorecard = Some(sc);
                        }
                        match vision_res {
                            Ok(vision) => {
                                let text = ProjectVisionResponse::vision_text(&vision);
                                let vision_saving = pane.is_active_project_vision_saving();
                                let is_composing = pane.vision_editor.is_composing();
                                if pane.vision_conflict_latest.is_none()
                                    && should_apply_vision_response(VisionReloadCheck {
                                        preserve_vision,
                                        started_while_vision_saving,
                                        vision_saving,
                                        is_composing,
                                        captured_save_gen: vision_save_gen,
                                        current_save_gen: pane.vision_save_generation,
                                        shown: pane.vision_editor.text(),
                                        saved: &pane.vision_raw,
                                        incoming: &text,
                                    })
                                {
                                    pane.show_vision(&text);
                                    pane.vision_rev = vision.rev.clone();
                                    pane.vision_read = Some(vision);
                                } else if pane.vision_conflict_latest.is_none()
                                    && !started_while_vision_saving
                                    && !vision_saving
                                    && !is_composing
                                    && vision_save_gen == pane.vision_save_generation
                                    && text == pane.vision_raw
                                {
                                    pane.vision_rev = vision.rev.clone();
                                    pane.vision_read = Some(vision);
                                }
                            }
                            Err(err) if !from_event => pane.record_error(&err.to_string(), cx),
                            Err(_) => {}
                        }
                    }
                    if std::mem::take(&mut pane.reload_again) {
                        pane.load(ReloadKind::Event, cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn field_index(field: FiField) -> usize {
        match field {
            FiField::AdmitWorkKey => 0,
            FiField::AdmitTitle => 1,
            FiField::VisionText => 2,
            FiField::IncidentSummary => 3,
            FiField::IncidentTarget => 4,
            FiField::DailyBudgetUsd => 5,
            FiField::SpotCheckNote => 6,
            FiField::SpecChangesFeedback => 7,
        }
    }

    fn composer_for(&self, field: FiField) -> &ComposerBuffer {
        match field {
            FiField::AdmitWorkKey => &self.admit_work_key,
            FiField::AdmitTitle => &self.admit_title,
            FiField::VisionText => &self.vision_editor.buffer,
            FiField::IncidentSummary => &self.incident_summary,
            FiField::IncidentTarget => &self.incident_target,
            FiField::DailyBudgetUsd => &self.daily_budget_input,
            FiField::SpotCheckNote => &self.spot_check_note,
            FiField::SpecChangesFeedback => &self.spec_changes_feedback,
        }
    }

    fn composer_for_mut(&mut self, field: FiField) -> &mut ComposerBuffer {
        match field {
            FiField::AdmitWorkKey => &mut self.admit_work_key,
            FiField::AdmitTitle => &mut self.admit_title,
            FiField::VisionText => &mut self.vision_editor.buffer,
            FiField::IncidentSummary => &mut self.incident_summary,
            FiField::IncidentTarget => &mut self.incident_target,
            FiField::DailyBudgetUsd => &mut self.daily_budget_input,
            FiField::SpotCheckNote => &mut self.spot_check_note,
            FiField::SpecChangesFeedback => &mut self.spec_changes_feedback,
        }
    }

    fn selected_range_for(&self, field: FiField) -> Range<usize> {
        if field == FiField::VisionText {
            self.vision_editor.selected_range()
        } else {
            self.composer_for(field).selected_range()
        }
    }

    fn caret_utf8_for(&self, field: FiField) -> usize {
        if field == FiField::VisionText {
            self.vision_editor.caret_utf8()
        } else {
            self.composer_for(field).selected_range().end
        }
    }

    fn set_cursor_utf8_for(&mut self, field: FiField, byte_offset: usize) {
        if field == FiField::VisionText {
            self.vision_editor.set_cursor_utf8(byte_offset);
        } else {
            self.composer_for_mut(field).set_cursor_utf8(byte_offset);
        }
    }

    fn focus_field(&mut self, field: FiField, window: &mut Window, cx: &mut Context<Self>) {
        self.active_field = Some(field);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub fn run_factory_control(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .trigger_factory_control(&pid, action, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(loop_rec) => {
                            pane.error_message = None;
                            pane.status_message = Some(factory_control_success(
                                action,
                                &loop_rec,
                                pane.display_lang,
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn update_autonomy(&mut self, mode: FactoryAutonomyMode, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !is_autonomy_mode_button_enabled(mode, self.saved_daily_budget_usd(), self.busy) {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        let mode_wire = mode.as_str();
        let payload = build_autonomy_mode_payload(mode, self.effective_factory_limits());
        let next_limits = payload.get("limits").cloned().map(|next| {
            merge_preserved_local_post_merge_watch(self.effective_factory_limits(), next)
        });
        self.autonomy_mutation_generation = self.autonomy_mutation_generation.wrapping_add(1);
        let mutation_gen = self.autonomy_mutation_generation;
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_project_autonomy(&pid, &payload)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if !should_apply_autonomy_mutation_response(
                        pane.autonomy_mutation_generation,
                        mutation_gen,
                        pane.active_project_id.as_deref(),
                        &pid,
                    ) {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.autonomy_mode = Some(mode_wire.to_owned());
                            if let Some(limits) = next_limits {
                                pane.factory_limits = Some(limits);
                                pane.has_snapshot_limits = true;
                            }
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "실행 방식을 '{}' 모드로 바꿨습니다.",
                                "Run mode changed to '{}'.",
                                autonomy_mode_label(mode, pane.display_lang)
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn toggle_spec_approval(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(mode) = self.resolved_autonomy_mode() else {
            return;
        };
        if mode == FactoryAutonomyMode::DarkFactory {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        let next_enabled = !saved_spec_approval_enabled(self.effective_factory_limits());
        let payload = build_autonomy_payload_with_spec_approval(
            mode,
            self.effective_factory_limits(),
            next_enabled,
        );
        let Some(next_limits) = payload.get("limits").cloned().map(|next| {
            merge_preserved_local_post_merge_watch(self.effective_factory_limits(), next)
        }) else {
            return;
        };
        self.autonomy_mutation_generation = self.autonomy_mutation_generation.wrapping_add(1);
        let mutation_gen = self.autonomy_mutation_generation;
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_project_autonomy(&pid, &payload)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if !should_apply_autonomy_mutation_response(
                        pane.autonomy_mutation_generation,
                        mutation_gen,
                        pane.active_project_id.as_deref(),
                        &pid,
                    ) {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.factory_limits = Some(next_limits);
                            pane.has_snapshot_limits = true;
                            pane.status_message = Some(
                                if next_enabled {
                                    pane.display_lang.text(
                                        "구현 전 계획 승인을 켰습니다.",
                                        "Plan approval before building is on.",
                                    )
                                } else {
                                    pane.display_lang.text(
                                        "구현 전 계획 승인을 껐습니다.",
                                        "Plan approval before building is off.",
                                    )
                                }
                                .to_string(),
                            );
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn can_edit_factory_tuning(&self) -> bool {
        can_edit_factory_tuning_flags(
            self.busy,
            self.loading,
            self.client.is_some(),
            self.active_project_id.is_some(),
            self.resolved_autonomy_mode().is_some(),
            self.has_loaded_limits_context(),
        )
    }

    fn can_edit_learn_from_reviews(&self) -> bool {
        self.can_edit_factory_tuning() && self.factory_state.is_some()
    }

    fn apply_factory_tuning_mutation(
        &mut self,
        payload: Value,
        next_limits: Option<Value>,
        update_learn_from_reviews: Option<bool>,
        success_message: String,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        self.autonomy_mutation_generation = self.autonomy_mutation_generation.wrapping_add(1);
        let mutation_gen = self.autonomy_mutation_generation;
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_project_autonomy(&pid, &payload)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if !should_apply_autonomy_mutation_response(
                        pane.autonomy_mutation_generation,
                        mutation_gen,
                        pane.active_project_id.as_deref(),
                        &pid,
                    ) {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(saved_loop) => {
                            pane.error_message = None;
                            if let Some(limits) = next_limits {
                                pane.factory_limits = Some(limits);
                                pane.has_snapshot_limits = true;
                            }
                            if let Some(enabled) = update_learn_from_reviews
                                && let Some(state) = pane.factory_state.as_mut()
                            {
                                apply_saved_tuning_to_factory_state(state, saved_loop, enabled);
                            }
                            pane.status_message = Some(success_message);
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn set_max_concurrent_builds(&mut self, value: u32, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !self.can_edit_factory_tuning() {
            return;
        }
        let Some(mode) = self.resolved_autonomy_mode() else {
            return;
        };
        let payload = match build_autonomy_payload_with_max_concurrent_builds(
            mode,
            self.effective_factory_limits(),
            value,
        ) {
            Ok(payload) => payload,
            Err(err) => {
                self.record_error(&err.to_string(), cx);
                return;
            }
        };
        let Some(next_limits) = payload.get("limits").cloned().map(|next| {
            merge_preserved_local_post_merge_watch(self.effective_factory_limits(), next)
        }) else {
            self.record_error(
                lang.text(
                    "동시 빌드 수 설정을 만들지 못했습니다.",
                    "Couldn't prepare the concurrent build setting.",
                ),
                cx,
            );
            return;
        };
        self.apply_factory_tuning_mutation(
            payload,
            Some(next_limits),
            None,
            lang_format!(
                lang,
                "동시 빌드 수를 {value}개로 저장했습니다.",
                "Concurrent builds saved as {value}."
            ),
            cx,
        );
    }

    pub(crate) fn set_max_fix_attempts(&mut self, value: u32, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !self.can_edit_factory_tuning() {
            return;
        }
        let Some(mode) = self.resolved_autonomy_mode() else {
            return;
        };
        let payload = match build_autonomy_payload_with_max_fix_attempts(
            mode,
            self.effective_factory_limits(),
            value,
        ) {
            Ok(payload) => payload,
            Err(err) => {
                self.record_error(&err.to_string(), cx);
                return;
            }
        };
        let Some(next_limits) = payload.get("limits").cloned().map(|next| {
            merge_preserved_local_post_merge_watch(self.effective_factory_limits(), next)
        }) else {
            self.record_error(
                lang.text(
                    "리뷰 수정 횟수 설정을 만들지 못했습니다.",
                    "Couldn't prepare the review fix setting.",
                ),
                cx,
            );
            return;
        };
        self.apply_factory_tuning_mutation(
            payload,
            Some(next_limits),
            None,
            lang_format!(
                lang,
                "리뷰 수정 횟수를 {value}회로 저장했습니다.",
                "Review fix attempts saved as {value}."
            ),
            cx,
        );
    }

    pub(crate) fn toggle_learn_from_reviews(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if !self.can_edit_learn_from_reviews() {
            return;
        }
        let Some(mode) = self.resolved_autonomy_mode() else {
            return;
        };
        let next_enabled = !saved_learn_from_reviews(self.active_loop_record());
        let payload = match build_autonomy_payload_with_learn_from_reviews(mode, next_enabled) {
            Ok(payload) => payload,
            Err(err) => {
                self.record_error(&err.to_string(), cx);
                return;
            }
        };
        let message = if next_enabled {
            lang.text("리뷰 학습을 켰습니다.", "Learning from reviews is on.")
        } else {
            lang.text("리뷰 학습을 껐습니다.", "Learning from reviews is off.")
        }
        .to_string();
        self.apply_factory_tuning_mutation(payload, None, Some(next_enabled), message, cx);
    }

    pub(crate) fn save_daily_budget(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(mode) = self.resolved_autonomy_mode() else {
            return;
        };
        let raw_input = self.daily_budget_input_text().to_string();
        let input_state = parse_daily_budget_input(&raw_input);
        if !can_submit_daily_budget(
            input_state,
            Some(mode),
            self.has_loaded_limits_context(),
            self.busy,
        ) {
            return;
        }
        let next_budget = match input_state {
            DailyBudgetInputState::Valid(value) => Some(value),
            DailyBudgetInputState::Empty => None,
            DailyBudgetInputState::Invalid => return,
        };
        let Some(payload) =
            build_autonomy_payload_with_budget(mode, self.effective_factory_limits(), next_budget)
        else {
            return;
        };
        let Some(next_limits) = payload.get("limits").cloned().map(|next| {
            merge_preserved_local_post_merge_watch(self.effective_factory_limits(), next)
        }) else {
            return;
        };
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        self.autonomy_mutation_generation = self.autonomy_mutation_generation.wrapping_add(1);
        let mutation_gen = self.autonomy_mutation_generation;
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_project_autonomy(&pid, &payload)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if !should_apply_autonomy_mutation_response(
                        pane.autonomy_mutation_generation,
                        mutation_gen,
                        pane.active_project_id.as_deref(),
                        &pid,
                    ) {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.factory_limits = Some(next_limits);
                            pane.has_snapshot_limits = true;
                            if pane.daily_budget_input.text() == raw_input {
                                pane.daily_budget_dirty = false;
                                set_composer(
                                    &mut pane.daily_budget_input,
                                    &format_daily_budget_input(next_budget),
                                );
                            }
                            pane.status_message = Some(match next_budget {
                                Some(value) => lang_format!(
                                    pane.display_lang,
                                    "일일 예산을 ${value}로 저장했습니다.",
                                    "Daily budget saved as ${value}."
                                ),
                                None => pane
                                    .display_lang
                                    .text("일일 예산을 비웠습니다.", "Daily budget cleared.")
                                    .to_string(),
                            });
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn admit_work(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        let work_key = self.admit_work_key.text().trim().to_string();
        if work_key.is_empty() {
            self.record_error(
                lang.text(
                    "이슈·작업 번호를 입력해 주세요.",
                    "Enter an issue or work number.",
                ),
                cx,
            );
            return;
        }
        let title_raw = self.admit_title.text().trim().to_string();
        let req = FactoryAdmitRequest {
            work_key,
            stage: Some("queued".to_string()),
            title: if title_raw.is_empty() {
                None
            } else {
                Some(title_raw)
            },
            description: None,
        };
        self.admit_mutation_generation = self.admit_mutation_generation.wrapping_add(1);
        let mutation_gen = self.admit_mutation_generation;
        self.busy = true;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .admit_factory_item(&pid, &req)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if !should_apply_admit_response(
                        pane.admit_mutation_generation,
                        mutation_gen,
                        pane.active_project_id.as_deref(),
                        &pid,
                    ) {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(item) => {
                            pane.error_message = None;
                            set_composer(&mut pane.admit_work_key, "");
                            set_composer(&mut pane.admit_title, "");
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "할 일을 목록에 추가했습니다 ({}).",
                                "Added to the work list ({}).",
                                item.work_key
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn generate_digest(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .create_factory_digest(&pid, None)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(digest) => {
                            pane.error_message = None;
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "진행 요약을 만들었습니다 ({}).",
                                "Progress summary created ({}).",
                                digest.day
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn item_retry(&mut self, item_id: String, mode: &'static str, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .retry_factory_item(&pid, &item_id, mode)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.status_message = Some(
                                if mode == "rebuild" {
                                    pane.display_lang.text(
                                        "다시 구현 대기열에 올렸습니다.",
                                        "Queued to build again.",
                                    )
                                } else {
                                    pane.display_lang.text(
                                        "다시 검토를 요청했습니다.",
                                        "Requested another review.",
                                    )
                                }
                                .to_string(),
                            );
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn item_dismiss(&mut self, item_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .dismiss_factory_item(&pid, &item_id, Some("Dismissed from desktop workbench"))
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn clear_spec_changes_feedback(&mut self) {
        self.spec_changes_target = None;
        self.spec_changes_feedback.clear();
        if self.active_field == Some(FiField::SpecChangesFeedback) {
            self.active_field = None;
        }
    }

    pub fn open_spec_changes_editor(&mut self, item_id: String, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        self.active_tab = FactoryIncidentsTab::Factory;
        self.clear_spec_changes_feedback();
        self.spec_changes_notice = None;
        self.spec_changes_target = Some(item_id);
        self.active_field = Some(FiField::SpecChangesFeedback);
        self.status_message = Some(
            lang.text(
                "수정 요청 사유를 입력한 뒤 '수정 요청 보내기'를 눌러 주세요.",
                "Enter a reason, then press Send change request.",
            )
            .to_string(),
        );
        self.reload(cx);
        cx.notify();
    }

    fn item_spec(
        &mut self,
        item_id: String,
        decision: &'static str,
        feedback: Option<String>,
        version: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let validated_feedback = if decision == "changes_requested" {
            let raw = feedback.as_deref().unwrap_or("");
            match validate_spec_changes_feedback(raw, lang) {
                Ok(text) => Some(text),
                Err(message) => {
                    self.spec_changes_notice = Some((item_id, message));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        let conn_epoch = self.connection_epoch;
        self.busy = true;
        self.error_message = None;
        self.spec_changes_notice = None;
        let submitted_item_id = item_id.clone();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .decide_factory_item_spec(
                    &pid,
                    &item_id,
                    decision,
                    validated_feedback.as_deref(),
                    version.as_deref(),
                )
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send((pid, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.connection_epoch != conn_epoch
                        || pane.active_project_id.as_deref() != Some(pid.as_str())
                    {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.error_message = None;
                            if pane.spec_changes_target.as_deref()
                                == Some(submitted_item_id.as_str())
                            {
                                pane.clear_spec_changes_feedback();
                                pane.spec_changes_notice = None;
                            }
                            pane.status_message = Some(
                                if decision == "approve" {
                                    pane.display_lang
                                        .text("작업 계획을 승인했습니다.", "Work plan approved.")
                                } else {
                                    pane.display_lang.text(
                                        "작업 계획 수정을 요청했습니다.",
                                        "Work plan changes requested.",
                                    )
                                }
                                .to_string(),
                            );
                            pane.reload(cx);
                        }
                        Err(err) => {
                            let parsed = format_factory_error(&err, pane.display_lang);
                            let should_refresh = matches!(
                                parsed.conflict,
                                Some(
                                    FactoryConflictKind::SpecChanged
                                        | FactoryConflictKind::SpecNotPending
                                )
                            );
                            pane.record_error(&err, cx);
                            if decision == "changes_requested" {
                                pane.spec_changes_notice =
                                    Some((submitted_item_id, parsed.message));
                            }
                            if should_refresh {
                                pane.reload_for_change(&pid, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn clear_spot_check_note(&mut self) {
        self.spot_check_target = None;
        self.spot_check_note.clear();
        if self.active_field == Some(FiField::SpotCheckNote) {
            self.active_field = None;
        }
    }

    fn item_spot_check(&mut self, item_id: String, state: &'static str, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        let note = if state == "problem" {
            match validate_spot_check_problem_note(self.spot_check_note.text(), lang) {
                Ok(text) => Some(text),
                Err(message) => {
                    self.spot_check_notice = Some((item_id, Err(message)));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        self.spot_check_notice = None;
        self.busy = true;
        self.error_message = None;
        self.spot_check_generation = self.spot_check_generation.wrapping_add(1);
        let generation = self.spot_check_generation;
        let submitted_target = self.spot_check_target.clone();
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .spot_check_factory_item(&pid, &item_id, state, note.as_deref())
                .await;
            let _ = tx.send((pid, item_id, res)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((pid, item_id, res)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.spot_check_generation != generation
                        || pane.active_project_id.as_ref() != Some(&pid)
                    {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            if pane.spot_check_target == submitted_target
                                && let Some((id, _)) = &pane.spot_check_target
                                && id == &item_id
                            {
                                pane.clear_spot_check_note();
                            }
                            pane.error_message = None;
                            let note = if state == "looks_good" {
                                pane.display_lang.text("문제 없음으로 기록했습니다.", "Recorded as no problem.")
                            } else {
                                pane.display_lang.text("문제 표시를 기록했습니다.", "Problem recorded.")
                            };
                            pane.spot_check_notice = Some((item_id, Ok(note)));
                            pane.reload(cx);
                        }
                        Err(err) => {
                            let message = match err {
                                desk_protocol::DeskError::Transport(_) => pane.display_lang.text("기록을 저장하지 못했습니다. 연결을 확인한 뒤 다시 시도해 주세요.", "The record was not saved. Check your connection and try again.").to_owned(),
                                other => format_factory_error(&other.to_string(), pane.display_lang).message,
                            };
                            pane.spot_check_notice = Some((item_id, Err(message)));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn is_active_project_vision_saving(&self) -> bool {
        is_project_vision_save_in_flight(
            self.vision_saving,
            self.active_project_id.as_deref(),
            &self.in_flight_vision_saves,
        )
    }

    pub(crate) fn save_vision(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.vision_conflict_latest.is_some()
            || !can_start_vision_save(
                self.loading,
                self.busy,
                self.is_active_project_vision_saving(),
                self.vision_editor.is_composing(),
            )
        {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            self.record_error(
                lang.text(
                    "활성 프로젝트를 먼저 선택해 주세요.",
                    "Select an active project first.",
                ),
                cx,
            );
            return;
        };
        if self.in_flight_vision_saves.contains(&pid) {
            return;
        }
        let read = self.vision_read.clone();
        let was_read = read.is_some();
        if read
            .as_ref()
            .is_some_and(|read| read.vision_text().len() > VISION_ROOM)
        {
            self.record_error(lang.text(VISION_TOO_LONG, VISION_TOO_LONG_EN), cx);
            return;
        }
        let submitted_pid = pid.clone();
        let submitted_text = self.vision_text().to_string();
        let req_text = submitted_text.clone();
        self.in_flight_vision_saves.insert(submitted_pid.clone());
        self.vision_saving = true;
        let conn_epoch = self.connection_epoch;
        self.vision_save_generation = self.vision_save_generation.wrapping_add(1);
        let save_gen = self.vision_save_generation;
        self.error_message = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .save_project_vision(&pid, &req_text, read.as_ref())
                .await;
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.connection_epoch != conn_epoch {
                        return;
                    }
                    pane.in_flight_vision_saves.remove(&submitted_pid);
                    if pane.vision_save_generation != save_gen {
                        if should_reload_after_stale_vision_save(
                            pane.active_project_id.as_deref(),
                            &submitted_pid,
                        ) {
                            pane.reload_preserving_vision(cx);
                        } else {
                            cx.notify();
                        }
                        return;
                    }
                    pane.vision_saving = false;
                    match res {
                        Ok(ProjectVisionSave::NotSaved(latest)) => {
                            pane.vision_raw = latest.vision_text();
                            pane.vision_rev = latest.rev.clone();
                            pane.vision_read = Some(latest);
                            pane.record_error(
                                if was_read {
                                    pane.display_lang.text(VISION_CHANGED_ELSEWHERE, VISION_CHANGED_ELSEWHERE_EN)
                                } else {
                                    pane.display_lang.text(VISION_READ_LATE, VISION_READ_LATE_EN)
                                },
                                cx,
                            );
                        }
                        Ok(ProjectVisionSave::Saved(saved)) => {
                            pane.vision_rev = saved.rev.clone();
                            pane.vision_conflict_latest = None;
                            pane.vision_read = Some(saved);
                            let current_text = pane.vision_text().to_string();
                            if let Some(msg) = reconcile_vision_save_success(
                                pane.vision_save_generation,
                                save_gen,
                                pane.active_project_id.as_deref(),
                                &submitted_pid,
                                &submitted_text,
                                &current_text,
                                &mut pane.vision_raw,
                            pane.display_lang) {
                                pane.error_message = None;
                                pane.status_message = Some(msg.to_string());
                            }
                            pane.vision_save_generation =
                                pane.vision_save_generation.wrapping_add(1);
                        }
                        Err(err) => {
                            if pane.active_project_id.as_deref() == Some(submitted_pid.as_str()) {
                                if let Some(latest) = parse_vision_conflict(&err) {
                                    record_vision_conflict(
                                        &mut pane.vision_conflict_latest,
                                        latest,
                                    );
                                    pane.record_error(
                                        pane.display_lang.text("다른 곳에서 비전 문서가 먼저 바뀌었어요. 작성 중인 초안은 유지했습니다. 충돌 해소 방법을 골라 주세요.", "The vision doc changed elsewhere first. Your draft is kept. Choose how to resolve the conflict."),
                                        cx,
                                    );
                                } else {
                                    let message = err.refusal_message().unwrap_or_else(|| {
                                        pane.display_lang.text("비전 문서를 저장하지 못했어요. 잠시 뒤 다시 시도해 주세요.", "Couldn't save the vision doc. Try again shortly.")
                                            .to_string()
                                    });
                                    pane.record_error(&message, cx);
                                }
                            }
                            pane.vision_save_generation =
                                pane.vision_save_generation.wrapping_add(1);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn submit_incident_action(
        &mut self,
        action: &'static str,
        draft_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        if self.busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.record_error(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                ),
                cx,
            );
            return;
        };
        if is_incident_publish_action(action) && !self.incident_publish_supported() {
            self.record_error(
                lang.text(
                    INCIDENT_PUBLISH_UNSUPPORTED_NOTICE,
                    INCIDENT_PUBLISH_UNSUPPORTED_NOTICE_EN,
                ),
                cx,
            );
            return;
        }
        let summary = self.incident_summary.text().trim().to_string();
        if action == "report" && summary.is_empty() {
            self.record_error(
                lang.text(
                    "장애 증상이나 재현 방법을 먼저 입력해 주세요.",
                    "Enter the symptoms or steps to reproduce first.",
                ),
                cx,
            );
            return;
        }
        let target = self.incident_target.text().to_string();
        let selected = draft_id.as_deref().unwrap_or_default();
        let typed = match incident_action::typed_value(action, &target, selected, lang) {
            Ok(typed) => typed,
            Err(reason) => {
                self.record_error(reason, cx);
                return;
            }
        };
        let mut payload = serde_json::Map::new();
        if let Some(id) = draft_id.filter(|s| !s.is_empty()) {
            payload.insert("id".to_string(), Value::String(id.clone()));
            payload.insert("draftId".to_string(), Value::String(id));
        }
        if action == "report" {
            payload.insert("summary".to_string(), Value::String(summary));
        }
        if let Some(pid) = self.active_project_id.as_deref() {
            payload.insert("projectId".to_string(), Value::String(pid.to_string()));
        }
        self.busy = true;
        self.error_message = None;
        self.incident_action_gen = self.incident_action_gen.wrapping_add(1);
        let asked = self.incident_action_gen;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = incident_action::send(&client, action, payload, typed, lang).await;
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if !should_apply_incident_action_response(pane.incident_action_gen, asked) {
                        #[cfg(feature = "test-support")]
                        {
                            pane.stale_incident_responses_dropped += 1;
                        }
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(ack) => {
                            pane.error_message = None;
                            if action == "report" {
                                set_composer(&mut pane.incident_summary, "");
                            } else if pane.incident_target.text() == target {
                                set_composer(&mut pane.incident_target, "");
                            }
                            let store = pane
                                .incidents_store
                                .get_or_insert_with(IncidentsStoreResponse::default);
                            store.upsert_record_value(&ack.record);
                            pane.load_incident_draft_detail(ack.id.clone(), cx);
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "{} 처리를 기록했습니다 ({}).",
                                "{} was recorded ({}).",
                                incident_action_label(action, pane.display_lang),
                                ack.id
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.record_error(&err, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn utf8_index_for_point(&self, field: FiField, point: Point<Pixels>) -> usize {
        let text = self.composer_for(field).text();
        if text.is_empty() {
            return 0;
        }
        if field == FiField::VisionText {
            let origin = self
                .vision_text_origin
                .or_else(|| {
                    self.field_bounds[Self::field_index(field)]
                        .map(|b| gpui::point(b.left(), b.top() + px(space::S0_5U)))
                })
                .unwrap_or_else(|| gpui::point(px(0.0), px(0.0)));
            let line_height = px(VISION_LINE_HEIGHT_PX);
            let mut y = origin.y;
            let mut offset = 0usize;
            for (seg, line) in text.split('\n').zip(self.vision_wrapped_lines.iter()) {
                let height = line.size(line_height).height;
                if point.y < y + height {
                    let relative = gpui::point(
                        (point.x - origin.x).max(px(0.0)),
                        (point.y - y).max(px(0.0)),
                    );
                    let idx = line
                        .closest_index_for_position(relative, line_height)
                        .unwrap_or_else(|idx| idx);
                    return floor_char_boundary(
                        text,
                        (offset + idx.min(seg.len())).min(text.len()),
                    );
                }
                y += height;
                offset += seg.len() + 1;
            }
            return text.len();
        }

        let ix = Self::field_index(field);
        if let (Some(bounds), Some(line)) =
            (self.field_bounds[ix], self.field_single_lines[ix].as_ref())
        {
            let rel_x = single_line_hit_x(point.x, bounds.left(), self.field_scroll_x[ix]);
            let idx = line.closest_index_for_x(rel_x).min(text.len());
            return floor_char_boundary(text, idx);
        }
        text.len()
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let primary_mod = ks.modifiers.platform || ks.modifiers.control;
        if self.active_tab == FactoryIncidentsTab::Vision
            && primary_mod
            && !ks.modifiers.shift
            && ks.key.as_str() == "s"
            && !self.vision_editor.is_composing()
        {
            self.save_vision(cx);
            cx.stop_propagation();
            return;
        }
        let Some(field) = self.active_field_for_current_tab() else {
            return;
        };
        if field == FiField::VisionText {
            if self.vision_editor.is_composing() {
                return;
            }
            if primary_mod {
                match ks.key.as_str() {
                    "v" => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                            let normalized = normalize_input_text(field, &text);
                            self.vision_editor.replace_text_in_range(None, &normalized);
                            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                            cx.notify();
                            cx.stop_propagation();
                        }
                        return;
                    }
                    "c" => {
                        if let Some(sel) = self.vision_editor.selected_text() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                            cx.stop_propagation();
                        }
                        return;
                    }
                    "x" => {
                        if let Some(sel) = self.vision_editor.cut_selected() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                            cx.notify();
                            cx.stop_propagation();
                        }
                        return;
                    }
                    _ => {}
                }
            }
            match self.vision_editor.handle_keystroke(
                ks.key.as_str(),
                primary_mod,
                ks.modifiers.shift,
            ) {
                VisionKeyOutcome::SaveRequested => {
                    self.save_vision(cx);
                    cx.stop_propagation();
                }
                VisionKeyOutcome::Handled => {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                    cx.stop_propagation();
                }
                VisionKeyOutcome::Ignored => {}
            }
            return;
        }
        if primary_mod {
            match ks.key.as_str() {
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        let normalized = normalize_input_text(field, &text);
                        self.composer_for_mut(field)
                            .replace_text_in_range(None, &normalized);
                        if field == FiField::DailyBudgetUsd {
                            self.daily_budget_dirty = true;
                        }
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
                "a" => {
                    self.composer_for_mut(field).select_all();
                    cx.notify();
                    cx.stop_propagation();
                }
                "c" => {
                    if let Some(sel) = self.composer_for(field).selected_text() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                        cx.stop_propagation();
                    }
                }
                "x" => {
                    if let Some(sel) = self.composer_for(field).selected_text() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                        self.composer_for_mut(field).backspace();
                        if field == FiField::DailyBudgetUsd {
                            self.daily_budget_dirty = true;
                        }
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
                _ => {}
            }
            return;
        }
        let buf = self.composer_for_mut(field);
        if buf.is_composing() {
            return;
        }
        match ks.key.as_str() {
            "backspace" => {
                buf.backspace();
                if field == FiField::DailyBudgetUsd {
                    self.daily_budget_dirty = true;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "delete" => {
                buf.delete();
                if field == FiField::DailyBudgetUsd {
                    self.daily_budget_dirty = true;
                }
                cx.stop_propagation();
                cx.notify();
            }
            "enter" if field == FiField::DailyBudgetUsd => {
                self.save_daily_budget(cx);
                cx.stop_propagation();
            }
            "left" => {
                buf.move_left();
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                buf.move_right();
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                buf.move_home();
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                buf.move_end();
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn render_input_box(
        &self,
        id: &'static str,
        field: FiField,
        placeholder: &'static str,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let is_multiline = field == FiField::VisionText;
        let focused = self.active_field_for_current_tab() == Some(field)
            && self.focus_handle.is_focused(window);
        let buf = self.composer_for(field);
        let mut box_el = div()
            .id(id)
            .w_full()
            .min_w_0()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(panel_border(palette, focused))
            .overflow_hidden()
            .flex()
            .items_start()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let next_cursor = this.utf8_index_for_point(field, event.position);
                    this.set_cursor_utf8_for(field, next_cursor);
                    this.focus_field(field, window, cx);
                }),
            );
        if is_multiline {
            box_el = box_el
                .min_h(px(factory_incidents_layout::FIELD_MULTILINE_MIN_HEIGHT_PX))
                .px(px(space::S3U))
                .py(px(space::S2_5U));
        } else {
            box_el = box_el
                .h(px(
                    if matches!(field, FiField::SpotCheckNote | FiField::SpecChangesFeedback) {
                        crate::theme::component_size::CONTROL_LG
                    } else {
                        factory_incidents_layout::FIELD_SINGLELINE_HEIGHT_PX
                    },
                ))
                .px(px(space::S2_5U))
                .py(px(space::S1_5U));
        }
        box_el.child(FiFieldHook {
            pane: cx.entity().clone(),
            field,
            palette,
            placeholder,
            text: buf.text().to_string(),
            selected: self.selected_range_for(field),
            caret_utf8: self.caret_utf8_for(field),
            marked: if field == FiField::VisionText {
                self.vision_editor.marked_range()
            } else {
                buf.marked_range()
            },
            focused,
            caret_visible: focused,
        })
    }

    fn render_tab_intro(&self, palette: &'static ThemePalette) -> gpui::Div {
        let lang = self.display_lang;
        div()
            .w_full()
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(rgb(palette.fg3))
            .child(self.active_tab.subtitle(lang))
    }

    pub(crate) fn render_top_bar_title_group(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut tabs = render_segmented_toggle_group(palette);

        for (ix, tab) in FactoryIncidentsTab::ALL.into_iter().enumerate() {
            let active = self.active_tab == tab;
            tabs = tabs.child(
                render_segmented_toggle_item(("fi-tab", ix), tab.label(lang), active, palette)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_tab(tab, cx);
                    })),
            );
        }

        let project_label = self
            .active_project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(lang.text("프로젝트 미선택", "No project selected"));

        self.probe_children(
            "fi-top-left",
            div()
                .min_w(px(dim::legacy::D220))
                .max_w_full()
                .flex_1()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2_5U))
                .child(render_row_title_semibold(palette).child(lang_format!(
                    lang,
                    "팩토리 · 장애 ({project_label})",
                    "Factory & Incidents ({project_label})"
                )))
                .child(self.probe_children("fi-tabs", tabs)),
        )
    }

    pub(crate) fn render_top_bar(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        self.probe_children(
            "fi-top-bar",
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S5U))
                .py(px(space::legacy::PX11))
                .bg(rgb(palette.surface_card))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(self.render_top_bar_title_group(palette, cx))
                .child(
                    self.probe_children(
                        "fi-top-actions",
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(self.factory_stop.clone())
                            .child(
                                render_secondary_button_frame("fi-refresh-btn", palette)
                                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                                    .child(icon_svg(
                                        IconName::Refresh,
                                        12.0,
                                        Hsla::from(rgb(palette.fg2)),
                                    ))
                                    .child(lang.text("새로고침", "Refresh")),
                            ),
                    ),
                ),
        )
    }

    pub(crate) fn render_autonomy_chips(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let current_mode = self
            .autonomy_mode
            .as_deref()
            .and_then(FactoryAutonomyMode::parse);
        let mut autonomy_chips = render_wrap_row_tight();
        let saved_budget = self.saved_daily_budget_usd();
        for (ix, mode) in FactoryAutonomyMode::ALL.into_iter().enumerate() {
            let active = current_mode == Some(mode);
            let enabled = is_autonomy_mode_button_enabled(mode, saved_budget, self.busy);
            let chip = if enabled {
                render_pill_toggle_button(
                    ("fi-autonomy", ix),
                    autonomy_mode_label(mode, lang),
                    active,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_autonomy(mode, cx);
                }))
            } else {
                div()
                    .id(("fi-autonomy", ix))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.text_disabled))
                    .cursor_default()
                    .child(autonomy_mode_label(mode, lang))
            };
            autonomy_chips = autonomy_chips.child(chip);
        }
        self.probe_children("fi-autonomy-chips", autonomy_chips)
    }

    fn cost_readout(&self, id: &'static str, label: String) -> gpui::Stateful<gpui::Div> {
        let text = gpui::StyledText::new(label);
        let layout = text.layout().clone();
        div()
            .child(text)
            .when_some(self.layout_probe.clone(), |row, probe| {
                row.on_children_prepainted(move |children, _, _| {
                    if let Some(bounds) = children.first() {
                        probe
                            .borrow_mut()
                            .push((format!("{id}:{}", layout.text()), *bounds));
                    }
                })
            })
            .id(id)
    }

    pub(crate) fn render_daily_budget_header(&self, palette: &'static ThemePalette) -> gpui::Div {
        let lang = self.display_lang;
        let spend_summary = self.spend_today_summary();
        let over_budget = self.is_daily_budget_exceeded();
        render_wrap_row_between()
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(DAILY_BUDGET_LABEL_KO, DAILY_BUDGET_LABEL_EN)),
            )
            .when_some(spend_summary, |d, summary| {
                d.child(
                    self.cost_readout("fi-spend-today-readout", summary)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if over_budget {
                            palette.needs
                        } else {
                            palette.fg2
                        })),
                )
            })
    }

    pub(crate) fn render_daily_budget_section(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let current_mode = self.resolved_autonomy_mode();
        let input_state = parse_daily_budget_input(self.daily_budget_input_text());
        let can_save = can_submit_daily_budget(
            input_state,
            current_mode,
            self.has_loaded_limits_context(),
            self.busy,
        );
        let (save_bg, save_fg) = primary_action_style(palette, can_save);

        let mut save_button = div()
            .id("fi-daily-budget-save-btn")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S3_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(save_bg)
            .text_color(save_fg)
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .child(lang.text(DAILY_BUDGET_SAVE_BUTTON_KO, DAILY_BUDGET_SAVE_BUTTON_EN));
        if can_save {
            save_button = save_button
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.save_daily_budget(cx)));
        } else {
            save_button = save_button.cursor_default();
        }

        let input_row =
            render_wrap_row()
                .child(div().min_w(px(space::S9U + space::S9U)).flex_1().child(
                    self.render_input_box(
                        "fi-daily-budget-input",
                        FiField::DailyBudgetUsd,
                        lang.text("예: 25", "e.g. 25"),
                        window,
                        palette,
                        cx,
                    ),
                ))
                .child(save_button);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(self.render_daily_budget_header(palette))
            .child(self.probe_children("fi-daily-budget-row", input_row))
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(DAILY_BUDGET_HELPER_KO, DAILY_BUDGET_HELPER_EN)),
            )
    }

    pub(crate) fn render_kpi_strip(&self, palette: &'static ThemePalette) -> gpui::Div {
        let lang = self.display_lang;
        let sc = self.scorecard.as_ref();
        let metrics = [
            (
                lang.text("완료", "Done"),
                sc.map(|s| s.finished.to_string())
                    .unwrap_or_else(|| "0".to_string()),
            ),
            (
                lang.text("머지됨", "Merged"),
                sc.map(|s| s.merged.to_string())
                    .unwrap_or_else(|| "0".to_string()),
            ),
            (
                lang.text("한 번에 통과", "Passed first try"),
                sc.map(|s| s.first_pass.to_string())
                    .unwrap_or_else(|| "0".to_string()),
            ),
            (
                lang.text("실패", "Failed"),
                sc.map(|s| s.failed.to_string())
                    .unwrap_or_else(|| "0".to_string()),
            ),
            (
                lang.text("미해결 점검", "Open checks"),
                sc.map(|s| format!("{}/{}", s.spot_problems, s.spot_checked))
                    .unwrap_or_else(|| "0/0".to_string()),
            ),
            (
                lang.text("최근 30일 비용", "Cost, last 30 days"),
                sc.map(|s| format!("${:.2}", s.cost_usd))
                    .unwrap_or_else(|| "$0.00".to_string()),
            ),
        ];
        let mut scorecard_row = div().w_full().flex().flex_wrap().gap(px(space::S2U));
        for (label, val) in metrics {
            scorecard_row = scorecard_row.child(
                div()
                    .min_w(px(dim::legacy::D124))
                    .flex_1()
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX11))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(label),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(val),
                    ),
            );
        }
        self.probe_children("fi-kpi-strip", scorecard_row)
    }

    pub(crate) fn render_stage_duration_report(
        &self,
        palette: &'static ThemePalette,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let lang = self.display_lang;
        let durations = self
            .scorecard
            .as_ref()
            .map(|s| s.stage_durations.as_slice())?;
        if durations.is_empty() {
            return None;
        }
        let max_median = durations
            .iter()
            .map(|entry| entry.median_duration_ms.max(0))
            .max()
            .unwrap_or(1)
            .max(1);
        let mut rows = div().w_full().flex().flex_col().gap(px(space::S2U));
        for entry in durations {
            let (stage_label, tone) = factory_stage_badge(&entry.stage, lang);
            let ratio =
                ((entry.median_duration_ms.max(0) as f32) / (max_median as f32)).clamp(0.06, 1.0);
            let (fg_color, _, _) = palette.badge_colors(tone);
            rows = rows.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        render_row_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S2U))
                                    .child(status_pill(palette, "•", stage_label, tone))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child(lang_format!(
                                                lang,
                                                "{}건",
                                                "{} items",
                                                entry.item_count
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(lang_format!(
                                        lang,
                                        "중앙 {} · 평균 {} · 최대 {}",
                                        "Median {} · Average {} · Max {}",
                                        format_factory_duration_ms(entry.median_duration_ms),
                                        format_factory_duration_ms(entry.avg_duration_ms),
                                        format_factory_duration_ms(entry.max_duration_ms),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(space::S1U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.s2))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(ratio))
                                    .rounded(px(radius::PILL))
                                    .bg(fg_color),
                            ),
                    ),
            );
        }
        Some(
            div()
                .id("fi-stage-duration-report")
                .w_full()
                .p(px(space::S3_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("단계별 소요 시간 리포트", "Time spent per stage")),
                )
                .child(rows),
        )
    }

    pub(crate) fn render_vision_checklist_card_header(
        title: &'static str,
        ok: bool,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
    ) -> gpui::Div {
        let tone = if ok {
            StatusTone::Done
        } else {
            StatusTone::Needs
        };
        render_row_between_tight()
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(title),
            )
            .child(
                status_pill(
                    palette,
                    if ok { "✓" } else { "•" },
                    if ok {
                        lang.text("충족", "Filled in")
                    } else {
                        lang.text("미작성", "Missing")
                    },
                    tone,
                )
                .flex_shrink_0(),
            )
    }

    pub(crate) fn render_vision_checklist(&self, palette: &'static ThemePalette) -> gpui::Div {
        let lang = self.display_lang;
        let summary = analyze_vision_markdown(self.vision_text());
        let checks = [
            (
                lang.text("목표", "Goals"),
                lang.text("# 목표", "# Goals"),
                summary.has_goals,
            ),
            (
                lang.text("대상 사용자", "Users"),
                lang.text("# 대상 사용자", "# Users"),
                summary.has_users,
            ),
            (
                lang.text("원칙", "Principles"),
                lang.text("# 원칙", "# Principles"),
                summary.has_principles,
            ),
            (
                lang.text("제외 범위", "Out of scope"),
                lang.text("# 제외 범위", "# Out of scope"),
                summary.has_out_of_scope,
            ),
            (
                lang.text("품질 기준", "Quality bar"),
                lang.text("# 품질 기준", "# Quality bar"),
                summary.has_quality_bar,
            ),
        ];

        let mut checklist_grid = div().w_full().flex().flex_wrap().gap(px(space::S2U));
        for (title, heading_hint, ok) in checks {
            checklist_grid = checklist_grid.child(
                div()
                    .min_w(px(dim::legacy::D156))
                    .flex_1()
                    .px(px(space::legacy::PX11))
                    .py(px(space::legacy::PX9))
                    .rounded(px(radius::MD))
                    .bg(if ok {
                        palette.tint_bg(palette.done)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if ok {
                        palette.tint_border(palette.done)
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(Self::render_vision_checklist_card_header(
                        title, ok, palette, lang,
                    ))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(heading_hint),
                    ),
            );
        }
        checklist_grid
    }

    pub(crate) fn render_factory_title_pill_group(
        loop_label: &'static str,
        loop_tone: StatusTone,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S2U))
            .child(
                render_row_title_semibold(palette)
                    .child(lang.text("자동 실행 설정", "Automation settings")),
            )
            .child(status_pill(palette, "●", loop_label, loop_tone).flex_shrink_0())
    }

    pub(crate) fn render_factory_worker_status(
        &self,
        palette: &'static ThemePalette,
    ) -> Option<gpui::Div> {
        let lang = self.display_lang;
        let line =
            factory_worker_status_line(self.factory_state().and_then(|s| s.worker.as_ref()), lang)?;
        Some(
            div()
                .w_full()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.needs))
                .child(line),
        )
    }

    pub(crate) fn render_factory_everyday_buttons(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .id("fi-ctrl-tick")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(cta_bg)
                    .text_color(cta_fg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.run_factory_control("factory/tick", cx);
                    }))
                    .child(lang.text("다음 단계 진행", "Run next step")),
            )
            .child(
                render_secondary_button(
                    "fi-ctrl-scout",
                    lang.text("할 일 찾기", "Find work"),
                    palette,
                )
                .px(px(space::legacy::PX11))
                .py(px(space::S1_5U))
                .text_color(rgb(palette.fg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.run_factory_control("factory/scout", cx);
                })),
            )
            .child(
                render_secondary_button(
                    "fi-ctrl-resume",
                    lang.text("다시 시작", "Resume"),
                    palette,
                )
                .px(px(space::legacy::PX11))
                .py(px(space::S1_5U))
                .text_color(rgb(palette.fg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.run_factory_control("factory/resume", cx);
                })),
            )
            .child(
                render_secondary_button(
                    "fi-ctrl-digest",
                    lang.text("진행 요약 만들기", "Create progress summary"),
                    palette,
                )
                .px(px(space::legacy::PX11))
                .py(px(space::S1_5U))
                .text_color(rgb(palette.fg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.generate_digest(cx);
                })),
            )
    }

    pub(crate) fn render_factory_item_title_row(
        stage_label: &'static str,
        tone: StatusTone,
        title: String,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        render_wrap_row_tight()
            .child(status_pill(palette, "•", stage_label, tone).flex_shrink_0())
            .child(
                div()
                    .min_w(px(dim::legacy::D140))
                    .flex_1()
                    .truncate()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(title),
            )
    }

    pub(crate) fn render_incident_row_header(
        action_label: &'static str,
        tone: StatusTone,
        entry_id: String,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        render_wrap_row_tight()
            .child(status_pill(palette, "•", action_label, tone).flex_shrink_0())
            .child(
                div()
                    .min_w(px(dim::legacy::D120))
                    .flex_1()
                    .truncate()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(entry_id),
            )
    }

    pub(crate) fn render_spec_approval_toggle_row(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let lang = self.display_lang;
        if self.resolved_autonomy_mode() == Some(FactoryAutonomyMode::DarkFactory) {
            return None;
        }
        let enabled = saved_spec_approval_enabled(self.effective_factory_limits());
        let (badge_label, badge_tone) = if enabled {
            (lang.text("켜짐", "On"), StatusTone::Done)
        } else {
            (lang.text("꺼짐", "Off"), StatusTone::Idle)
        };
        let row = div()
            .w_full()
            .px(px(space::legacy::PX11))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .min_w(px(space::S9U + space::S9U + space::S8U))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(lang.text("구현 전 계획 승인", "Approve plans before building")),
                            )
                            .child(status_pill(palette, "•", badge_label, badge_tone).flex_shrink_0()),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("켜면 대기 중인 할 일을 바로 구현하지 않고 작업 계획 승인을 먼저 요청합니다.", "When on, waiting work asks for plan approval before it is built.")),
                    ),
            )
            .child(
                render_secondary_button(
                    "fi-spec-approval-toggle",
                    if enabled { lang.text("승인 끄기", "Turn off approval") } else { lang.text("승인 켜기", "Turn on approval") },
                    palette,
                )
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .text_color(rgb(palette.fg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_spec_approval(cx);
                })),
            );
        Some(self.probe_children("fi-spec-approval-section", row))
    }

    pub(crate) fn render_factory_tuning_section(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let can_edit = self.can_edit_factory_tuning();
        let learn_loaded = self.factory_state.is_some();
        let can_edit_learn = self.can_edit_learn_from_reviews();
        let concurrent = saved_max_concurrent_builds(self.effective_factory_limits());
        let max_fixes = saved_max_fix_attempts(self.effective_factory_limits());
        let learn_enabled = learn_loaded && saved_learn_from_reviews(self.active_loop_record());
        let can_dec = can_edit && concurrent > 1;
        let dec_value = concurrent.saturating_sub(1).max(1);
        let inc_value = concurrent.saturating_add(1);

        let mut dec_btn = render_secondary_button("fi-max-concurrent-dec", "-", palette)
            .px(px(space::S2_5U))
            .py(px(space::S1_5U));
        if can_dec {
            dec_btn =
                dec_btn
                    .text_color(rgb(palette.fg))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_max_concurrent_builds(dec_value, cx);
                    }));
        } else {
            dec_btn = dec_btn
                .text_color(rgb(palette.text_disabled))
                .cursor_default();
        }

        let mut inc_btn = render_secondary_button("fi-max-concurrent-inc", "+", palette)
            .px(px(space::S2_5U))
            .py(px(space::S1_5U));
        if can_edit {
            inc_btn =
                inc_btn
                    .text_color(rgb(palette.fg))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_max_concurrent_builds(inc_value, cx);
                    }));
        } else {
            inc_btn = inc_btn
                .text_color(rgb(palette.text_disabled))
                .cursor_default();
        }

        let concurrent_row = div()
            .id("fi-max-concurrent-row")
            .w_full()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .min_w(px(space::S9U + space::S9U + space::S8U))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("동시 빌드 수", "Concurrent builds")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text(
                                "한 번에 동시에 구현하는 작업 개수예요.",
                                "How many tasks are built at the same time.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .flex_shrink_0()
                    .child(dec_btn)
                    .child(
                        div()
                            .id("fi-max-concurrent-value")
                            .min_w(px(space::S7U))
                            .flex()
                            .justify_center()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(concurrent.to_string()),
                    )
                    .child(inc_btn),
            );

        let mut fix_group = render_segmented_toggle_group(palette);
        for option in 0..=MAX_FACTORY_FIX_ATTEMPTS {
            let active = max_fixes == option;
            let mut chip = render_segmented_toggle_item(
                ("fi-max-fix-opt", option as usize),
                lang_format!(lang, "{option}회", "{option}×"),
                active,
                palette,
            );
            if can_edit {
                chip = chip
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_max_fix_attempts(option, cx);
                    }));
            } else {
                chip = chip.text_color(rgb(palette.text_disabled)).cursor_default();
            }
            fix_group = fix_group.child(chip);
        }

        let fix_row = div()
            .id("fi-max-fix-row")
            .w_full()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .min_w(px(space::S9U + space::S9U + space::S8U))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("리뷰 수정 횟수", "Review fix attempts")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("리뷰에서 수정을 요청했을 때 자동으로 고치는 최대 횟수예요. 0회면 바로 사람에게 확인을 요청해요.", "The most times a review change request is fixed automatically. With 0, a person is asked right away.")),
                    ),
            )
            .child(fix_group);

        let (learn_badge, learn_tone, learn_btn_label) = if !learn_loaded {
            (
                lang.text("불러오는 중", "Loading"),
                StatusTone::Idle,
                lang.text("학습 설정", "Learning settings"),
            )
        } else if learn_enabled {
            (
                lang.text("켜짐", "On"),
                StatusTone::Done,
                lang.text("학습 끄기", "Turn off learning"),
            )
        } else {
            (
                lang.text("꺼짐", "Off"),
                StatusTone::Idle,
                lang.text("학습 켜기", "Turn on learning"),
            )
        };
        let mut learn_btn =
            render_secondary_button("fi-learn-from-reviews-toggle", learn_btn_label, palette)
                .px(px(space::S2_5U))
                .py(px(space::S1_5U));
        if can_edit_learn {
            learn_btn =
                learn_btn
                    .text_color(rgb(palette.fg))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_learn_from_reviews(cx);
                    }));
        } else {
            learn_btn = learn_btn
                .text_color(rgb(palette.text_disabled))
                .cursor_default();
        }

        let learn_row = div()
            .id("fi-learn-from-reviews-row")
            .w_full()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .min_w(px(space::S9U + space::S9U + space::S8U))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(lang.text("리뷰 학습", "Learn from reviews")),
                            )
                            .child(
                                status_pill(palette, "•", learn_badge, learn_tone).flex_shrink_0(),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("켜면 리뷰 교훈을 저장해 다음 구현·리뷰 브리핑에 반영합니다.", "When on, review lessons are saved and added to the next build and review briefing.")),
                    ),
            )
            .child(learn_btn);

        let section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(concurrent_row)
            .child(fix_row)
            .child(learn_row);
        self.probe_children("fi-factory-tuning-section", section)
    }

    pub(crate) fn render_post_merge_watch_settings_row(
        &self,
        palette: &'static ThemePalette,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let lang = self.display_lang;
        if !self.post_merge_watch_available() {
            return None;
        }
        let settings = PostMergeWatchSettings::from_limits(self.effective_factory_limits())
            .unwrap_or_default();
        let (badge_label, badge_tone) = if settings.enabled {
            (lang.text("켜짐", "On"), StatusTone::Done)
        } else {
            (lang.text("꺼짐", "Off"), StatusTone::Idle)
        };
        let envs = if settings.environments.is_empty() {
            lang.text("지정 안 됨", "Not set").to_string()
        } else {
            settings.environments.join(", ")
        };
        let health = settings
            .health_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(lang.text("지정 안 됨", "Not set"))
            .to_string();
        let migrations =
            post_merge_migration_paths_label(settings.migration_paths.as_deref(), lang);
        Some(
            div()
                .id("fi-post-merge-settings")
                .w_full()
                .px(px(space::legacy::PX11))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(lang.text("병합 뒤 배포 감시", "Watch deployment after merge")),
                                )
                                .child(
                                    status_pill(palette, "•", badge_label, badge_tone)
                                        .flex_shrink_0(),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text("읽기 전용 · 웹에서 변경", "Read-only · change on the web")),
                        ),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang_format!(lang,
                            "배포 환경: {envs} · 서비스 응답: {health} · 마이그레이션 경로: {migrations}", "Environments: {envs} · Service response: {health} · Migration paths: {migrations}"
                        )),
                ),
        )
    }

    pub(crate) fn render_post_merge_watch_card(
        &self,
        ix: usize,
        post_merge: &PostMergeState,
        palette: &'static ThemePalette,
    ) -> gpui::Stateful<gpui::Div> {
        let lang = self.display_lang;
        let (label, tone) = post_merge_result_badge(post_merge.result, lang);
        let source_line = post_merge.source.map(|src| {
            lang_format!(
                lang,
                "실패 신호: {}",
                "Failure signal: {}",
                post_merge_signal_label(src, lang)
            )
        });
        let time_line = match (
            format_post_merge_timestamp_local(post_merge.since.as_deref()),
            format_post_merge_timestamp_local(post_merge.until.as_deref()),
        ) {
            (Some(since), Some(until)) => Some(lang_format!(
                lang,
                "시작 {since} · 기한 {until}",
                "Started {since} · Due {until}"
            )),
            (Some(since), None) => Some(lang_format!(lang, "시작 {since}", "Started {since}")),
            (None, Some(until)) => Some(lang_format!(lang, "기한 {until}", "Due {until}")),
            (None, None) => None,
        };
        let no_deployment = post_merge.has_no_deployment_record();
        let reason_line = post_merge
            .human_reason
            .map(|reason| post_merge_human_reason(reason, lang));
        let revert = post_merge.revert.as_ref();

        div()
            .id(("fi-post-merge-card", ix))
            .w_full()
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("병합 뒤 배포 감시", "Deployment watch after merge")),
                    )
                    .child(status_pill(palette, "•", label, tone).flex_shrink_0()),
            )
            .when_some(source_line, |d, line| {
                d.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(line),
                )
            })
            .when_some(time_line, |d, line| {
                d.child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(line),
                )
            })
            .when(no_deployment, |d| {
                d.child(
                    div()
                        .id(("fi-post-merge-no-deployment", ix))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text("배포 기록 없음", "No deployment record")),
                )
            })
            .when_some(reason_line, |d, line| {
                d.child(
                    div()
                        .id(("fi-post-merge-reason", ix))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(line),
                )
            })
            .when_some(revert, |d, rev| {
                let pr_label = lang_format!(lang, "되돌리기 PR #{}", "Revert PR #{}", rev.number);
                let check_label = post_merge_revert_check_label(rev.check, lang);
                let safe_url = post_merge_safe_url(&rev.url);
                d.child(
                    div()
                        .id(("fi-post-merge-revert", ix))
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(match safe_url {
                            Some(url) => render_secondary_button(
                                ("fi-post-merge-revert-link", ix),
                                pr_label,
                                palette,
                            )
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .text_color(rgb(palette.fg))
                            .on_click(move |_, _, cx| {
                                cx.open_url(&url);
                            })
                            .into_any_element(),
                            None => div()
                                .id(("fi-post-merge-revert-link", ix))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(pr_label)
                                .into_any_element(),
                        })
                        .child(
                            div()
                                .id(("fi-post-merge-revert-check", ix))
                                .min_w_0()
                                .flex_1()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(check_label),
                        ),
                )
            })
    }

    pub(crate) fn render_factory_digests_section(
        &self,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let digests = self
            .factory_state
            .as_ref()
            .map(|s| s.digests.as_slice())
            .unwrap_or(&[]);
        let mut section = div().w_full().flex().flex_col().gap(px(space::S2U)).child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(lang_format!(
                    lang,
                    "진행 요약 ({})",
                    "Progress summaries ({})",
                    digests.len()
                )),
        );
        if digests.is_empty() {
            section = section.child(
                div()
                    .id("fi-digests-empty")
                    .w_full()
                    .px(px(space::S5U))
                    .py(px(space::S5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(lang.text("아직 만든 진행 요약이 없습니다", "No progress summaries yet")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("위의 '진행 요약 만들기'를 누르면 최근 작업 결과가 날짜별로 이곳에 쌓입니다.", "Press Create progress summary above and recent results will collect here by date.")),
                    ),
            );
            return self.probe_children("fi-digests-section", section);
        }

        for (ix, record) in digests.iter().take(10).enumerate() {
            let summary = summarize_factory_digest(record, lang);
            let counts = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U))
                .flex_shrink_0()
                .child(
                    status_pill(
                        palette,
                        "•",
                        lang_format!(lang, "완료 {}", "Done {}", summary.shipped_count),
                        StatusTone::Done,
                    )
                    .flex_shrink_0(),
                )
                .child(
                    status_pill(
                        palette,
                        "•",
                        lang_format!(
                            lang,
                            "진행·대기 {}",
                            "In progress · waiting {}",
                            summary.waiting_count
                        ),
                        if summary.waiting_count > 0 {
                            StatusTone::Running
                        } else {
                            StatusTone::Idle
                        },
                    )
                    .flex_shrink_0(),
                )
                .child(
                    status_pill(
                        palette,
                        "•",
                        lang_format!(
                            lang,
                            "제외·실패 {}",
                            "Excluded · failed {}",
                            summary.rejected_count
                        ),
                        if summary.rejected_count > 0 {
                            StatusTone::Failed
                        } else {
                            StatusTone::Idle
                        },
                    )
                    .flex_shrink_0(),
                );
            let mut card = div()
                .id(("fi-digest-card", ix))
                .w_full()
                .p(px(space::legacy::PX13))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    render_wrap_row_between()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(summary.day),
                                )
                                .when(!summary.created_at.is_empty(), |d| {
                                    d.child(render_mono_caption(palette).child(summary.created_at))
                                }),
                        )
                        .child(counts),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg2))
                        .child(summary.summary_text),
                );
            if !summary.highlights.is_empty() {
                let mut list = div()
                    .w_full()
                    .pt(px(space::S1U))
                    .border_t_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U));
                for line in summary.highlights {
                    list = list.child(
                        div()
                            .w_full()
                            .min_w(px(space::S9U + space::S9U))
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(line),
                    );
                }
                card = card.child(list);
            }
            section = section.child(card);
        }
        self.probe_children("fi-digests-section", section)
    }

    pub(crate) fn render_factory_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(self.render_tab_intro(palette));
        let loop_record = self.active_loop_record();
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let vision_summary = analyze_vision_markdown(self.vision_text());
        let vision_is_empty =
            self.vision_raw.trim().is_empty() && vision_summary.filled_sections == 0;

        let current_mode = self
            .autonomy_mode
            .as_deref()
            .and_then(FactoryAutonomyMode::parse);
        let has_valid_saved_budget = self.saved_daily_budget_usd().is_some();
        let autonomy_chips = self.render_autonomy_chips(palette, cx);
        let daily_budget_section = self.render_daily_budget_section(window, palette, cx);

        let mode_description = match current_mode {
            Some(mode) => format!(
                "{}: {}",
                autonomy_mode_label(mode, lang),
                autonomy_mode_description(mode, lang)
            ),
            None => lang_format!(
                lang,
                "기본 실행 방식은 '{}'입니다. {}",
                "The default run mode is '{}'. {}",
                autonomy_mode_label(FactoryAutonomyMode::Assisted, lang),
                autonomy_mode_description(FactoryAutonomyMode::Assisted, lang)
            ),
        };

        let paused_banner = loop_record
            .filter(|rec| {
                let state = rec.state.trim();
                state == "paused"
                    || (state == "stopped" && rec.paused_reason() == Some("regression"))
            })
            .and_then(FactoryLoopRecord::paused_reason)
            .map(|reason| factory_paused_reason(reason, lang));
        let post_merge_available = self.post_merge_watch_available();
        let factory_flow_steps = factory_flow_steps(
            loop_record.map(|l| l.state.as_str()),
            vision_summary.filled_sections,
            vision_summary.total_sections,
            vision_is_empty,
            lang,
        );

        col = col.child(
            div()
                .w_full()
                .p(px(space::S4U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S3U))
                .child(render_row_title_semibold(palette).child(lang.text("자동 실행 설정", "Automation settings")))
                .child(nara_flow(&factory_flow_steps, palette))
                .when_some(self.factory_state().and_then(|s| s.start_throttle.as_ref()), |d, throttle| {
                    let reason = throttle.reason.as_str();
                    let detail = throttle.detail.as_deref().unwrap_or_default();
                    let label = lang_format!(lang, "비용을 확인하지 못해 새 실행 시작을 멈춤 ({reason}) {detail}", "New runs are paused because the cost could not be confirmed ({reason}) {detail}");
                    d.child(self.cost_readout("fi-start-throttle", label).w_full()
                        .text_size(px(type_scale::XS2)).text_color(rgb(palette.needs)))
                })
                .when_some(self.factory_state().and_then(|s| s.worker_refusal.as_ref()), |d, refusal| {
                    let label = lang_format!(lang, "새 작업을 시작하지 않아요. {}", "No new work will start. {}", refusal.message);
                    d.child(self.cost_readout("fi-worker-refusal", label).w_full()
                        .text_size(px(type_scale::XS2)).text_color(rgb(palette.needs)))
                })
                .when_some(self.render_factory_worker_status(palette), |d, line| {
                    d.child(line)
                })
                .when_some(paused_banner, |d, reason_text| {
                    d.child(
                        div()
                            .id("fi-paused-reason-banner")
                            .w_full()
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(palette.tint_bg(palette.needs))
                            .border_1()
                            .border_color(palette.tint_border(palette.needs))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg))
                            .child(reason_text),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg3))
                                .child(lang.text("실행 방식", "Run mode")),
                        )
                        .child(autonomy_chips)
                        .when(!has_valid_saved_budget, |d| {
                            d.child(
                                div()
                                    .id("fi-budget-mode-gate-hint")
                                    .w_full()
                                    .px(px(space::S3U))
                                    .py(px(space::S2U))
                                    .rounded(px(radius::MD))
                                    .bg(palette.tint_bg(palette.needs))
                                    .border_1()
                                    .border_color(palette.tint_border(palette.needs))
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_UI))
                                    .text_color(rgb(palette.fg2))
                                    .child(lang.text(DAILY_BUDGET_GATE_HINT_KO, DAILY_BUDGET_GATE_HINT_EN)),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .px(px(space::legacy::PX11))
                                .py(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_UI))
                                .text_color(rgb(palette.fg2))
                                .child(mode_description),
                        ),
                )
                .child(daily_budget_section)
                .when_some(self.render_spec_approval_toggle_row(palette, cx), |d, row| {
                    d.child(row)
                })
                .child(self.render_factory_tuning_section(palette, cx))
                .when_some(self.render_post_merge_watch_settings_row(palette), |d, row| {
                    d.child(row)
                })
                .when(vision_is_empty, |d| {
                    d.child(
                        div()
                            .w_full()
                            .px(px(space::legacy::PX11))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(palette.tint_bg(palette.needs))
                            .border_1()
                            .border_color(palette.tint_border(palette.needs))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D200))
                                    .flex_1()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_UI))
                                    .text_color(rgb(palette.fg2))
                                    .child(lang.text("비전 문서가 비어 있습니다. '자동 개발 · 사람 머지'나 '무인 자동 운영'을 쓰려면 먼저 비전 문서를 작성해 주세요.", "The vision doc is empty. Write it before using Automated · human merge or Fully autonomous.")),
                            )
                            .child(
                                div()
                                    .id("fi-vision-hint-jump")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX4_5))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.surface_card))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_vision_editor(window, cx);
                                    }))
                                    .child(lang.text("비전 문서 작성", "Write vision doc")),
                            ),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .pt(px(space::S1U))
                        .border_t_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(
                            render_wrap_row_between()
                                .child(self.render_factory_everyday_buttons(palette, cx))
                                .child(
                                    div()
                                        .id("fi-ctrl-kill")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::legacy::PX11))
                                        .py(px(space::S1_5U))
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_factory_control("kill-switch", cx);
                                        }))
                                        .child(lang.text("이 프로젝트 정지", "Stop this project")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text("다음 단계 진행은 대기 중인 일을 한 단계 실행하고, 할 일 찾기는 새 작업 후보를 찾습니다. 진행 요약 만들기는 최근 결과를 정리합니다.", "Run next step moves waiting work forward one step. Find work looks for new tasks. Create progress summary organizes recent results.")),
                        ),
                ),
        );

        col = col.child(self.render_kpi_strip(palette));
        if let Some(report) = self.render_stage_duration_report(palette) {
            col = col.child(report);
        }

        col = col.child(
            render_surface_card_column(palette)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(lang.text("할 일 직접 추가", "Add work")),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text("이슈 번호나 작업 ID를 넣으면 바로 대기 목록에 등록됩니다.", "Enter an issue number or work ID to add it to the waiting list.")),
                        ),
                )
                .child(
                    render_wrap_row()
                        .child(div().min_w(px(dim::legacy::D180)).flex_1().child(
                            self.render_input_box(
                                "fi-admit-key",
                                FiField::AdmitWorkKey,
                                lang.text("이슈·작업 번호 (예: issue:42)", "Issue or work number (e.g. issue:42)"),
                                window,
                                palette,
                                cx,
                            ),
                        ))
                        .child(div().min_w(px(dim::legacy::D200)).flex_1().child(
                            self.render_input_box(
                                "fi-admit-title",
                                FiField::AdmitTitle,
                                lang.text("작업 제목 (선택)", "Work title (optional)"),
                                window,
                                palette,
                                cx,
                            ),
                        ))
                        .child(
                            div()
                                .id("fi-admit-btn")
                                .px(px(space::S3_5U))
                                .py(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(cta_bg)
                                .text_color(cta_fg)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.admit_work(cx)))
                                .child(lang.text("목록에 추가", "Add to list")),
                        ),
                ),
        );

        let items: &[FactoryItemRecord] = self
            .factory_state
            .as_ref()
            .map(|s| s.items.as_slice())
            .unwrap_or(&[]);
        col = col.child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(lang_format!(
                    lang,
                    "할 일 목록 ({})",
                    "Work list ({})",
                    items.len()
                )),
        );
        if items.is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .px(px(space::S5U))
                    .py(px(space::S6U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(lang.text("등록된 할 일이 없습니다", "No work in the list")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("위에서 할 일을 직접 추가하거나 '할 일 찾기'를 눌러 작업을 가져오세요.", "Add work above or press Find work to bring in tasks.")),
                    ),
            );
        } else {
            for (ix, item) in items.iter().enumerate() {
                let (stage_label, tone) = factory_stage_badge(&item.stage, lang);
                let title = resolve_factory_item_title(&item.item, &item.work_key);
                let spec_pending = item.stage == "building"
                    && item
                        .item
                        .get("specApproval")
                        .and_then(|s| s.get("state"))
                        .and_then(Value::as_str)
                        == Some("pending");
                let spec_badge = factory_spec_approval_badge(item, lang);
                let fix_attempts_badge = factory_fix_attempts_badge(item, lang);
                let spec_feedback = item
                    .item
                    .get("specApproval")
                    .and_then(|s| s.get("feedback"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let id_retry = item.id.clone();
                let id_rebuild = item.id.clone();
                let id_dismiss = item.id.clone();
                let id_spec_ok = item.id.clone();
                let id_spec_req = item.id.clone();
                let ver_spec = item.spec_decision_version();
                let ver_spec_ok = ver_spec.clone();
                let ver_spec_req = ver_spec;
                let is_sample = item.item.get("spotCheck").is_some_and(Value::is_object);
                let post_merge = post_merge_available.then(|| item.post_merge()).flatten();
                let sample = item.pending_spot_check_at();
                let editing = self
                    .spot_check_target
                    .as_ref()
                    .is_some_and(|(id, at)| id == &item.id && sample == Some(at.as_str()));
                let spec_editing =
                    spec_pending && self.spec_changes_target.as_deref() == Some(item.id.as_str());

                if let Some((id, message)) = &self.spec_changes_notice
                    && id == &item.id
                {
                    col = col.child(
                        div()
                            .id("fi-spec-changes-notice")
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S3U))
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s1))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_UI))
                                    .text_color(rgb(palette.failed))
                                    .child(message.clone()),
                            )
                            .child(
                                render_secondary_button(
                                    "fi-spec-changes-notice-dismiss",
                                    lang.text("닫기", "Close"),
                                    palette,
                                )
                                .min_h(px(crate::theme::component_size::CONTROL_LG))
                                .min_w(px(crate::theme::component_size::CONTROL_LG))
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.spec_changes_notice = None;
                                        if this.spec_changes_target.is_some() {
                                            this.focus_field(
                                                FiField::SpecChangesFeedback,
                                                window,
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                }

                if let Some((id, result)) = &self.spot_check_notice
                    && id == &item.id
                {
                    let (color, message) = match result {
                        Ok(message) => (palette.done, *message),
                        Err(message) => (palette.failed, message.as_str()),
                    };
                    col = col.child(
                        div()
                            .id("fi-spot-notice")
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S3U))
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s1))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_UI))
                                    .text_color(rgb(color))
                                    .child(message.to_owned()),
                            )
                            .child(
                                render_secondary_button(
                                    "fi-spot-notice-dismiss",
                                    lang.text("닫기", "Close"),
                                    palette,
                                )
                                .min_h(px(crate::theme::component_size::CONTROL_LG))
                                .min_w(px(crate::theme::component_size::CONTROL_LG))
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.spot_check_notice = None;
                                        if this.spot_check_target.is_some() {
                                            this.focus_field(FiField::SpotCheckNote, window, cx);
                                        }
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                }
                col =
                    col.child(
                        div()
                            .id(("fi-item", ix))
                            .w_full()
                            .p(px(if is_sample {
                                space::S4U
                            } else {
                                space::legacy::PX13
                            }))
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2_5U))
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w_full()
                                    .flex_1()
                                    .flex_basis(gpui::rems(
                                        factory_incidents_layout::ITEM_SUMMARY_WIDTH_REM,
                                    ))
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S1U))
                                    .child(Self::render_factory_item_title_row(
                                        stage_label,
                                        tone,
                                        title,
                                        palette,
                                    ))
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(space::S1_5U))
                                            .child(
                                                div()
                                                    .min_w(px(space::S9U + space::S8U))
                                                    .flex_1()
                                                    .truncate()
                                                    .font_family(MONO_FONT_FAMILY)
                                                    .text_size(px(type_scale::XS3))
                                                    .text_color(rgb(palette.fg3))
                                                    .child(format!(
                                                        "{} · {}",
                                                        item.work_key, item.updated_at
                                                    )),
                                            )
                                            .when_some(spec_badge, |d, (label, badge_tone)| {
                                                d.child(
                                                    status_pill(palette, "•", label, badge_tone)
                                                        .flex_shrink_0(),
                                                )
                                            })
                                            .when_some(
                                                fix_attempts_badge,
                                                |d, (label, badge_tone)| {
                                                    d.child(
                                                        status_pill(
                                                            palette, "•", label, badge_tone,
                                                        )
                                                        .flex_shrink_0(),
                                                    )
                                                },
                                            ),
                                    )
                                    .when_some(spec_feedback, |d, fb| {
                                        d.child(
                                            div()
                                                .w_full()
                                                .text_size(px(type_scale::XS2))
                                                .text_color(rgb(palette.fg2))
                                                .child(lang_format!(lang, "수정 요청 메모: {fb}", "Change request note: {fb}")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::legacy::PX5))
                                    .flex_shrink_0()
                                    .when(spec_pending, |d| {
                                        d.child(
                                            div()
                                                .id(("fi-spec-approve", ix))
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .px(px(space::S2U))
                                                .py(px(space::legacy::PX4_5))
                                                .rounded(px(radius::SM))
                                                .bg(cta_bg)
                                                .border_1()
                                                .border_color(cta_bg)
                                                .text_size(px(type_scale::XS2))
                                                .text_color(cta_fg)
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.item_spec(
                                                        id_spec_ok.clone(),
                                                        "approve",
                                                        None,
                                                        ver_spec_ok.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(lang.text("계획 승인", "Approve plan")),
                                        )
                                        .when(spec_editing, |d| {
                                            d.child(
                                                render_secondary_button(
                                                    ("fi-spec-changes-cancel", ix),
                                                    lang.text("취소", "Cancel"),
                                                    palette,
                                                )
                                                .px(px(space::S2U))
                                                .py(px(space::legacy::PX4_5))
                                                .rounded(px(radius::SM))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.busy {
                                                        return;
                                                    }
                                                    this.clear_spec_changes_feedback();
                                                    this.spec_changes_notice = None;
                                                    cx.notify();
                                                })),
                                            )
                                        })
                                        .child(
                                            (if spec_editing {
                                                render_primary_button(
                                                    ("fi-spec-changes", ix),
                                                    lang.text("수정 요청 보내기", "Send change request"),
                                                    palette,
                                                    !self.busy,
                                                )
                                            } else {
                                                render_secondary_button(
                                                    ("fi-spec-changes", ix),
                                                    lang.text("수정 요청", "Request changes"),
                                                    palette,
                                                )
                                            })
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if this.busy {
                                                    return;
                                                }
                                                if this.spec_changes_target.as_deref()
                                                    == Some(id_spec_req.as_str())
                                                {
                                                    let feedback = this
                                                        .spec_changes_feedback
                                                        .text()
                                                        .to_string();
                                                    this.item_spec(
                                                        id_spec_req.clone(),
                                                        "changes_requested",
                                                        Some(feedback),
                                                        ver_spec_req.clone(),
                                                        cx,
                                                    );
                                                } else {
                                                    this.clear_spec_changes_feedback();
                                                    this.spec_changes_notice = None;
                                                    this.spec_changes_target =
                                                        Some(id_spec_req.clone());
                                                    this.focus_field(
                                                        FiField::SpecChangesFeedback,
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            })),
                                        )
                                    })
                                    .when(!is_sample, |actions| {
                                        actions
                                            .child(
                                                render_secondary_button(
                                                    ("fi-retry-review", ix),
                                                    lang.text("다시 검토", "Review again"),
                                                    palette,
                                                )
                                                .px(px(space::S2U))
                                                .py(px(space::legacy::PX4_5))
                                                .rounded(px(radius::SM))
                                                .text_color(rgb(palette.fg))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.item_retry(
                                                        id_retry.clone(),
                                                        "rereview",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                render_secondary_button(
                                                    ("fi-retry-rebuild", ix),
                                                    lang.text("다시 구현", "Build again"),
                                                    palette,
                                                )
                                                .px(px(space::S2U))
                                                .py(px(space::legacy::PX4_5))
                                                .rounded(px(radius::SM))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.item_retry(
                                                        id_rebuild.clone(),
                                                        "rebuild",
                                                        cx,
                                                    );
                                                })),
                                            )
                                    })
                                    .when_some(sample, |d, at| {
                                        let id = item.id.clone();
                                        let target = (item.id.clone(), at.to_owned());
                                        d.child(
                                            render_secondary_button(
                                                ("fi-spot-ok", ix),
                                                if editing { lang.text("취소", "Cancel") } else { lang.text("문제 없음", "No problem") },
                                                palette,
                                            )
                                            .min_h(px(crate::theme::component_size::CONTROL_LG))
                                            .min_w(px(crate::theme::component_size::CONTROL_LG))
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    if this.busy {
                                                        return;
                                                    }
                                                    if editing {
                                                        this.clear_spot_check_note();
                                                        this.spot_check_notice = None;
                                                        cx.notify();
                                                    } else {
                                                        this.item_spot_check(
                                                            id.clone(),
                                                            "looks_good",
                                                            cx,
                                                        );
                                                    }
                                                }),
                                            ),
                                        )
                                        .child(
                                            (if editing {
                                                render_primary_button(
                                                    ("fi-spot-problem", ix),
                                                    lang.text("문제 기록", "Record problem"),
                                                    palette,
                                                    !self.busy,
                                                )
                                            } else {
                                                render_secondary_button(
                                                    ("fi-spot-problem", ix),
                                                    lang.text("문제 표시", "Report problem"),
                                                    palette,
                                                )
                                            })
                                            .min_h(px(crate::theme::component_size::CONTROL_LG))
                                            .min_w(px(crate::theme::component_size::CONTROL_LG))
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if this.busy {
                                                    return;
                                                }
                                                if this.spot_check_target.as_ref() == Some(&target)
                                                {
                                                    this.item_spot_check(
                                                        target.0.clone(),
                                                        "problem",
                                                        cx,
                                                    );
                                                } else {
                                                    this.clear_spot_check_note();
                                                    this.spot_check_notice = None;
                                                    this.spot_check_target = Some(target.clone());
                                                    this.focus_field(
                                                        FiField::SpotCheckNote,
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            })),
                                        )
                                    })
                                    .when(!is_sample, |actions| {
                                        actions.child(
                                            div()
                                                .id(("fi-dismiss", ix))
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .px(px(space::S2U))
                                                .py(px(space::legacy::PX4_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s2))
                                                .border_1()
                                                .border_color(rgba(palette.line2))
                                                .text_size(px(type_scale::XS2))
                                                .text_color(rgb(palette.fg))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.item_dismiss(id_dismiss.clone(), cx);
                                                }))
                                                .child(lang.text("제외", "Exclude")),
                                        )
                                    }),
                            )
                            .when_some(post_merge, |d, pm| {
                                d.child(self.render_post_merge_watch_card(ix, &pm, palette))
                            })
                            .when(spec_editing, |d| {
                                d.child(self.render_input_box(
                                    "fi-spec-changes-feedback",
                                    FiField::SpecChangesFeedback,
                                    lang.text("무엇을 바꿔야 하는지 입력해 주세요 (필수, 4,000자 이하)", "Describe what needs to change (required, up to 4,000 characters)"),
                                    window,
                                    palette,
                                    cx,
                                ))
                            })
                            .when(editing, |d| {
                                d.child(self.render_input_box(
                                    "fi-spot-note",
                                    FiField::SpotCheckNote,
                                    lang.text("발견한 문제를 입력해 주세요 (필수)", "Describe the problem you found (required)"),
                                    window,
                                    palette,
                                    cx,
                                ))
                            }),
                    );
            }
        }

        col = col.child(self.render_factory_digests_section(palette));
        col = col.child(self.render_factory_lessons_section(palette, cx));

        col
    }

    fn resolve_vision_conflict_keep_draft(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let resolved_latest = self.vision_conflict_latest.clone();
        if resolve_vision_conflict_state(
            &mut self.vision_conflict_latest,
            &mut self.vision_rev,
            &mut self.vision_raw,
            false,
        )
        .is_some()
        {
            self.vision_read = resolved_latest;
            self.error_message = None;
            self.status_message = Some(
                lang.text("내 초안으로 덮어쓰기 기준을 맞췄어요. 다시 '비전 저장'을 누르면 원격 내용을 덮어씁니다.", "Your draft is ready to overwrite. Press Save vision again to replace the remote text.")
                    .to_string(),
            );
            cx.notify();
        }
    }

    fn resolve_vision_conflict_use_latest(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let resolved_latest = self.vision_conflict_latest.clone();
        if let Some(latest_text) = resolve_vision_conflict_state(
            &mut self.vision_conflict_latest,
            &mut self.vision_rev,
            &mut self.vision_raw,
            true,
        ) {
            self.vision_read = resolved_latest;
            self.vision_editor.reset(&latest_text);
            self.error_message = None;
            self.status_message = Some(
                lang.text(
                    "최신 비전 문서로 교체했습니다.",
                    "Replaced with the latest vision doc.",
                )
                .to_string(),
            );
            cx.notify();
        }
    }

    pub(crate) fn render_vision_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let vision_text = self.vision_text();
        let summary = analyze_vision_markdown(vision_text);
        let project_vision_saving = self.is_active_project_vision_saving();
        let has_conflict = self.vision_conflict_latest.is_some();
        let can_save = !has_conflict
            && can_start_vision_save(
                self.loading,
                self.busy,
                project_vision_saving,
                self.vision_editor.is_composing(),
            );
        let (cta_bg, cta_fg) = primary_action_style(palette, can_save);
        let checklist_grid = self.render_vision_checklist(palette);

        let line_count_label = if vision_text.trim().is_empty() {
            lang.text("비어 있음", "Empty").to_string()
        } else {
            lang_format!(lang, "{}줄", "{} lines", vision_text.lines().count())
        };

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(self.render_tab_intro(palette))
            .child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2_5U))
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D200))
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::legacy::PX3))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(lang_format!(lang,
                                                "비전 권장 항목 ({}/{})", "Recommended vision sections ({}/{})",
                                                summary.filled_sections, summary.total_sections
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .child(lang.text("자동 실행을 켜려면 비어 있지 않은 비전 문서를 저장해야 합니다. 아래 5개 권장 항목을 채우면 작업 방향이 분명해집니다.", "Save a vision doc that isn't empty to turn on automation. Filling in the 5 sections below makes the direction clear.")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .flex_shrink_0()
                                    .child(
                                        render_secondary_button(
                                            "fi-vision-fill-template",
                                            lang.text("기본 템플릿 채우기", "Fill in starter template"),
                                            palette,
                                        )
                                        .px(px(space::legacy::PX11))
                                        .py(px(space::S1_5U))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.apply_vision_template(cx);
                                        })),
                                    )
                                    .child(
                                        div()
                                            .id("fi-vision-save")
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(space::legacy::PX13))
                                            .py(px(space::S1_5U))
                                            .rounded(px(radius::MD))
                                            .bg(cta_bg)
                                            .text_color(cta_fg)
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .when(can_save, |d| {
                                                d.cursor_pointer().on_click(cx.listener(
                                                    |this, _, _, cx| {
                                                        this.save_vision(cx);
                                                    },
                                                ))
                                            })
                                            .child(if project_vision_saving {
                                                lang.text("저장 중…", "Saving…")
                                            } else {
                                                lang.text("비전 저장", "Save vision")
                                            }),
                                    ),
                            ),
                    )
                    .child(checklist_grid)
                    .when_some(self.vision_conflict_latest.as_ref(), |d, latest| {
                        let preview = format_vision_conflict_preview(latest, lang);
                        let rev_suffix = latest
                            .rev
                            .as_deref()
                            .map(|rev| format!(" (rev {rev})"))
                            .unwrap_or_default();
                        d.child(
                            div()
                                .w_full()
                                .p(px(space::S3U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgb(palette.needs))
                                .flex()
                                .flex_col()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg))
                                        .child(lang_format!(lang,
                                            "다른 곳에서 비전 문서가 먼저 수정되었어요{rev_suffix}. 아래 원격 최신 내용을 확인한 뒤 처리 방법을 골라 주세요.", "The vision doc was edited elsewhere first{rev_suffix}. Check the latest remote text below and choose what to do."
                                        )),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .p(px(space::S2U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s1))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .child(preview),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S2U))
                                        .child(
                                            render_secondary_button(
                                                "fi-vision-conflict-keep-draft",
                                                lang.text("내 초안으로 덮어쓰기", "Overwrite with my draft"),
                                                palette,
                                            )
                                            .px(px(space::legacy::PX11))
                                            .py(px(space::S1_5U))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.resolve_vision_conflict_keep_draft(cx);
                                            })),
                                        )
                                        .child(
                                            render_secondary_button(
                                                "fi-vision-conflict-use-latest",
                                                lang.text("최신 내용으로 교체", "Use the latest text"),
                                                palette,
                                            )
                                            .px(px(space::legacy::PX11))
                                            .py(px(space::S1_5U))
                                            .text_color(rgb(palette.fg2))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.resolve_vision_conflict_use_latest(cx);
                                            })),
                                        ),
                                ),
                        )
                    })
                    .when(!summary.protected_globs.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .px(px(space::S2_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(lang_format!(lang,
                                    "수정 금지 경로: {}", "Protected paths: {}",
                                    summary.protected_globs.join(", ")
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(
                        render_wrap_row_between()
                            .child(
                                render_ui_title_semibold(palette)
                                    .child(lang.text("비전 문서 편집", "Edit vision doc")),
                            )
                            .child(
                                render_mono_caption(palette)
                                    .child(format!(".agent-flow/VISION.md · {line_count_label}")),
                            ),
                    )
                    .child(self.render_input_box(
                        "fi-vision-editor",
                        FiField::VisionText,
                        lang.text("목표, 대상 사용자, 원칙, 제외 범위, 품질 기준을 적거나 '기본 템플릿 채우기'를 눌러 시작하세요.", "Write the goals, users, principles, scope limits, and quality bar, or press Fill in starter template to begin."),
                        window,
                        palette,
                        cx,
                    )),
            )
    }

    pub(crate) fn render_incidents_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);
        let entries = self.incident_entries();
        let selected = self
            .selected_incident_id()
            .and_then(|id| entries.iter().find(|d| d.id == id))
            .or_else(|| entries.first());

        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(self.render_tab_intro(palette))
            .child(
                div()
                    .w_full()
                    .px(px(space::S3_5U))
                    .py(px(space::legacy::PX11))
                    .rounded(px(radius::LG))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg2))
                    .child(lang.text("외부 전송은 기본으로 꺼져 있습니다. 접수된 내용은 바로 실행되지 않으며, 분류·승인·게시 모두 사용자가 직접 누를 때만 기록됩니다.", "External sending is off by default. Reports don't run right away. Triage, approval, and publishing are recorded only when you press them.")),
            )
            .child(
                div()
                    .w_full()
                    .p(px(space::legacy::PX15))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX9))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(lang.text("새 장애 초안 등록", "New incident draft")),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(lang.text("발생한 오류나 이상 동작을 짧게 적어 로컬 초안으로 저장합니다.", "Briefly describe the error or odd behavior to save it as a local draft.")),
                            ),
                    )
                    .child(
                        render_wrap_row()
                            .child(div().min_w(px(dim::legacy::D220)).flex_1().child(self.render_input_box(
                                "fi-inc-summary",
                                FiField::IncidentSummary,
                                lang.text("발생한 문제나 재현 방법을 간단히 적어 주세요.", "Briefly describe the problem or how to reproduce it."),
                                window,
                                palette,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("fi-inc-report-btn")
                                    .px(px(space::S3_5U))
                                    .py(px(space::S2U))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_incident_action("report", None, cx);
                                    }))
                                    .child(lang.text("초안 등록", "Create draft")),
                            ),
                    ),
            );

        if entries.is_empty() {
            let steps = [
                (
                    lang.text("1. 초안 등록", "1. Create a draft"),
                    lang.text(
                        "증상과 재현 방법을 로컬 초안으로 기록합니다.",
                        "Record the symptoms and steps to reproduce as a local draft.",
                    ),
                ),
                (
                    lang.text("2. 원인 확인·분류", "2. Find the cause and triage"),
                    lang.text(
                        "진단 전달, 담당자 변경, 중복 항목 합치기를 진행합니다.",
                        "Send diagnostics, change the owner, or merge duplicates.",
                    ),
                ),
                (
                    lang.text("3. 승인 후 게시", "3. Approve, then publish"),
                    lang.text(
                        "검토를 마친 뒤 사용자가 직접 승인하고 게시합니다.",
                        "After the review, you approve and publish it yourself.",
                    ),
                ),
            ];
            let mut step_row = div().w_full().flex().flex_wrap().gap(px(space::S2U));
            for (title, body) in steps {
                step_row = step_row.child(
                    div()
                        .min_w(px(dim::legacy::D180))
                        .flex_1()
                        .p(px(space::S3U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(body),
                        ),
                );
            }

            return col.child(
                div()
                    .w_full()
                    .p(px(space::S5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .gap(px(space::S3_5U))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child(lang.text("접수된 장애 초안이 없습니다", "No incident drafts")),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(lang.text("문제가 생기면 위 입력란에 증상을 적어 초안을 만드세요. 접수된 초안은 아래 순서로 처리합니다.", "If something goes wrong, describe it in the box above to create a draft. Drafts are handled in the order below.")),
                            ),
                    )
                    .child(step_row),
            );
        }

        for (ix, entry) in entries.iter().enumerate() {
            let is_selected = selected.is_some_and(|s| s.id == entry.id);
            let (action_label, tone) = incident_action_badge(&entry.action, lang);
            let summary = Self::incident_row_summary_text(entry, lang);
            let entry_id = entry.id.clone();

            col = col.child(
                div()
                    .id(("fi-inc-row", ix))
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(if is_selected {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.surface_card)
                    })
                    .border_1()
                    .border_color(if is_selected {
                        palette.active_border()
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.load_incident_draft_detail(entry_id.clone(), cx);
                    }))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D200))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(space::legacy::PX3))
                            .child(Self::render_incident_row_header(
                                action_label,
                                tone,
                                entry.id.clone(),
                                palette,
                            ))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("{summary} · {}", entry.updated_at)),
                            ),
                    ),
            );
        }

        if let Some(sel) = selected {
            let sel_id = sel.id.clone();
            let publish_supported = self.incident_publish_supported();
            let (needs_fg, needs_bg, needs_border) = palette.badge_colors(StatusTone::Needs);
            let mut action_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            for (ix, (act, ko, en)) in INCIDENT_TRIAGE_ACTIONS.into_iter().enumerate() {
                let label = lang.text(ko, en);
                let target_id = sel_id.clone();
                let blocked = is_incident_publish_action(act) && !publish_supported;
                let button = if blocked {
                    div()
                        .id(("fi-inc-act", ix))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .min_h(px(component_size::CONTROL_SM))
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .border(px(border::HAIRLINE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(space::S1U))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .bg(rgb(palette.s2))
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.text_disabled))
                        .cursor_default()
                        .child(label)
                } else {
                    render_secondary_button(("fi-inc-act", ix), label, palette)
                        .rounded(px(radius::SM))
                        .text_color(rgb(palette.fg))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.submit_incident_action(act, Some(target_id.clone()), cx);
                        }))
                };
                action_row = action_row.child(button);
            }

            col = col.child(
                div()
                    .w_full()
                    .p(px(space::legacy::PX15))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(palette.active_border())
                    .flex()
                    .flex_col()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang_format!(
                                lang,
                                "선택한 초안 처리 · {}",
                                "Selected draft · {}",
                                sel.id
                            )),
                    )
                    .when_some(sel.resolved_summary(), |d, summary_text| {
                        d.child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child(summary_text.to_string()),
                        )
                    })
                    .when(
                        self.draft_detail_loading
                            && self.draft_detail_id.as_deref() == Some(sel.id.as_str()),
                        |d| {
                            d.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(lang.text(
                                        "초안 상세 정보를 불러오는 중…",
                                        "Loading draft details…",
                                    )),
                            )
                        },
                    )
                    .when_some(
                        self.draft_detail_error
                            .as_deref()
                            .filter(|_| self.draft_detail_id.as_deref() == Some(sel.id.as_str())),
                        |d, msg| {
                            d.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.needs))
                                    .child(msg.to_string()),
                            )
                        },
                    )
                    .when_some(
                        self.selected_draft_detail
                            .as_ref()
                            .filter(|_| self.draft_detail_id.as_deref() == Some(sel.id.as_str())),
                        |d, detail| {
                            let repo = detail
                                .get("owner_repo")
                                .and_then(Value::as_str)
                                .unwrap_or("-");
                            let visibility = detail
                                .get("visibility")
                                .and_then(Value::as_str)
                                .unwrap_or("-");
                            let tracking_state = detail
                                .get("tracking")
                                .and_then(|t| t.get("status").or_else(|| t.get("url")))
                                .and_then(Value::as_str)
                                .unwrap_or(lang.text("없음", "None"));
                            d.child(
                                div()
                                    .id("fi-inc-draft-detail")
                                    .w_full()
                                    .p(px(space::S2_5U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(space::S2U))
                                    .child(render_mono_caption(palette).child(lang_format!(
                                        lang,
                                        "저장소: {repo}",
                                        "Repository: {repo}"
                                    )))
                                    .child(render_mono_caption(palette).child(lang_format!(
                                        lang,
                                        "공개 범위: {visibility}",
                                        "Visibility: {visibility}"
                                    )))
                                    .child(render_mono_caption(palette).child(lang_format!(
                                        lang,
                                        "추적: {tracking_state}",
                                        "Tracking: {tracking_state}"
                                    )))
                                    .children(self.shown_saved_values().into_iter().map(|saved| {
                                        render_mono_caption(palette)
                                            .max_w_full()
                                            .truncate()
                                            .child(saved)
                                    })),
                            )
                        },
                    )
                    .child(self.render_input_box(
                        "fi-inc-target",
                        FiField::IncidentTarget,
                        lang.text(incident_action::INPUT_HINT, incident_action::INPUT_HINT_EN),
                        window,
                        palette,
                        cx,
                    ))
                    .when(!publish_supported, |d| {
                        d.child(
                            div()
                                .id("fi-inc-publish-unsupported")
                                .w_full()
                                .px(px(space::S2_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::SM))
                                .bg(needs_bg)
                                .border_1()
                                .border_color(needs_border)
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(icon_svg(IconName::Alert, component_size::ICON_SM, needs_fg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(type_scale::XS2))
                                        .line_height(px(type_scale::LH_XS2))
                                        .text_color(needs_fg)
                                        .child(lang.text(
                                            INCIDENT_PUBLISH_UNSUPPORTED_NOTICE,
                                            INCIDENT_PUBLISH_UNSUPPORTED_NOTICE_EN,
                                        )),
                                ),
                        )
                    })
                    .child(action_row),
            );
        }

        col
    }
    pub(crate) fn render_error_banner_actions(
        &self,
        err: &FactoryBannerError,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let border = rgba(palette.line2);
        let show_vision_cta = err.kind == FactoryErrorKind::VisionRequired
            && self.active_tab() != FactoryIncidentsTab::Vision;
        let show_reload_cta = err
            .conflict
            .is_some_and(FactoryConflictKind::should_offer_reload);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .flex_shrink_0()
            .when(show_vision_cta, |d| {
                d.child(
                    div()
                        .id("fi-error-open-vision")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_card))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(border)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_vision_editor(window, cx);
                        }))
                        .child(lang.text("비전 문서 작성하기", "Write the vision doc")),
                )
            })
            .when(show_reload_cta, |d| {
                d.child(
                    div()
                        .id("fi-error-reload")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_card))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(border)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh(cx);
                        }))
                        .child(lang.text("새로고침", "Refresh")),
                )
            })
            .child(
                div()
                    .id("fi-error-dismiss")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::legacy::PX9))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.surface_card))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(border)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_error(cx);
                    }))
                    .child(lang.text("닫기", "Close")),
            )
    }

    pub(crate) fn render_error_banner(
        &self,
        err: &FactoryBannerError,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::legacy::PX18))
            .py(px(space::S2_5U))
            .bg(danger_bg)
            .border_b_1()
            .border_color(danger_border)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .min_w(px(space::S9U + space::S9U + space::S8U))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .when_some(err.conflict.map(|kind| kind.title(lang)), |d, title| {
                        d.child(
                            div()
                                .id("fi-error-conflict-title")
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(danger_fg)
                                .child(title),
                        )
                    })
                    .child(
                        div()
                            .id("fi-error-message")
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(danger_fg)
                            .child(err.message.clone()),
                    ),
            )
            .child(self.render_error_banner_actions(err, palette, cx))
    }
}

impl Focusable for FactoryIncidentsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for FactoryIncidentsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.active_field_for_current_tab()?;
        if field == FiField::VisionText {
            return self
                .vision_editor
                .text_for_range(range_utf16, adjusted_range);
        }
        self.composer_for_mut(field)
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.active_field_for_current_tab()?;
        if field == FiField::VisionText {
            return Some(UTF16Selection {
                range: self.vision_editor.selected_text_range_utf16(),
                reversed: self.vision_editor.is_selection_reversed(),
            });
        }
        Some(UTF16Selection {
            range: self.composer_for(field).selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let field = self.active_field_for_current_tab()?;
        if field == FiField::VisionText {
            return self.vision_editor.marked_text_range_utf16();
        }
        self.composer_for(field).marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.active_field_for_current_tab() {
            if field == FiField::VisionText {
                self.vision_editor.unmark_text();
            } else {
                self.composer_for_mut(field).unmark_text();
            }
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field_for_current_tab() else {
            return;
        };
        let normalized = normalize_input_text(field, text);
        if field == FiField::VisionText {
            self.vision_editor
                .replace_text_in_range(range_utf16, &normalized);
        } else {
            self.composer_for_mut(field)
                .replace_text_in_range(range_utf16, &normalized);
            if field == FiField::DailyBudgetUsd {
                self.daily_budget_dirty = true;
            }
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.active_field_for_current_tab() else {
            return;
        };
        let normalized = normalize_input_text(field, new_text);
        if field == FiField::VisionText {
            self.vision_editor.replace_and_mark_text_in_range(
                range_utf16,
                &normalized,
                new_selected_range,
            );
        } else {
            self.composer_for_mut(field).replace_and_mark_text_in_range(
                range_utf16,
                &normalized,
                new_selected_range,
            );
            if field == FiField::DailyBudgetUsd {
                self.daily_budget_dirty = true;
            }
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let field = self.active_field_for_current_tab()?;
        let ix = Self::field_index(field);
        let base = self.field_bounds[ix].unwrap_or(element_bounds);
        let caret = self.field_caret_pos[ix].unwrap_or_else(|| {
            gpui::point(base.left() + px(space::S1U), base.top() + px(space::S1U))
        });
        Some(Bounds::new(caret, size(px(space::S3U), px(space::S5U))))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let field = self.active_field_for_current_tab()?;
        let utf8_idx = self.utf8_index_for_point(field, point);
        if field == FiField::VisionText {
            return Some(
                self.vision_editor
                    .range_to_utf16(&(utf8_idx..utf8_idx))
                    .start,
            );
        }
        Some(
            self.composer_for(field)
                .range_to_utf16(&(utf8_idx..utf8_idx))
                .start,
        )
    }
}

impl Render for FactoryIncidentsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.display_lang;
        let palette = ThemePalette::for_mode(self.theme_mode);
        let current_tab = self.active_tab();

        let body_content = match current_tab {
            FactoryIncidentsTab::Factory => self.render_factory_tab(window, palette, cx),
            FactoryIncidentsTab::Vision => self.render_vision_tab(window, palette, cx),
            FactoryIncidentsTab::Incidents => self.render_incidents_tab(window, palette, cx),
        };

        let centered_col = div()
            .w_full()
            .max_w(px(dim::legacy::D960))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(body_content);

        let mut root = div()
            .id("factory-incidents-pane")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_top_bar(palette, cx));

        if let Some(err) = self.error_banner().cloned() {
            root = root.child(self.render_error_banner(&err, palette, cx));
        } else if let Some(msg) = self.status_message().map(str::to_owned) {
            root = root.child(
                div()
                    .id("fi-status-banner")
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::legacy::PX18))
                    .py(px(space::legacy::PX9))
                    .bg(palette.tint_bg(palette.done))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.done))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D200))
                            .flex_1()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.done))
                            .child(msg),
                    )
                    .child(
                        div()
                            .id("fi-status-dismiss")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::legacy::PX9))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_card))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_status(cx);
                            }))
                            .child(lang.text("닫기", "Close")),
                    ),
            );
        }

        root.child(
            render_fill_column().child(render_centered_block_scroll_viewport(
                "factory-incidents-scroll",
                &self.main_scroll,
                20.0,
                16.0,
                16.0,
                centered_col,
            )),
        )
    }
}

const VISION_LINE_HEIGHT_PX: f32 = space::S5U;
const VISION_MIN_CONTENT_HEIGHT_PX: f32 = dim::legacy::D220;
const FIELD_CARET_WIDTH_PX: f32 = space::legacy::PX1_5;

fn single_line_scroll_x(
    previous_scroll: Pixels,
    caret_x: Pixels,
    content_width: Pixels,
    viewport_width: Pixels,
) -> Pixels {
    let caret_width = px(FIELD_CARET_WIDTH_PX);
    let max_scroll = (content_width + caret_width - viewport_width).max(Pixels::ZERO);
    let mut scroll = previous_scroll.clamp(Pixels::ZERO, max_scroll);
    if caret_x < scroll {
        scroll = caret_x;
    } else if caret_x + caret_width > scroll + viewport_width {
        scroll = caret_x + caret_width - viewport_width;
    }
    scroll.clamp(Pixels::ZERO, max_scroll)
}

fn single_line_hit_x(point_x: Pixels, field_left: Pixels, scroll_x: Pixels) -> Pixels {
    (point_x - field_left + scroll_x).max(Pixels::ZERO)
}

struct FiFieldHook {
    pane: Entity<FactoryIncidentsPane>,
    field: FiField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    caret_utf8: usize,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

enum FiFieldLines {
    Single(Box<ShapedLine>),
    Wrapped(Vec<WrappedLine>),
}

struct FiFieldPrepaint {
    lines: FiFieldLines,
    line_height_px: f32,
    caret_pos: Point<Pixels>,
    wrap_width: Pixels,
    scroll_x: Pixels,
}

impl IntoElement for FiFieldHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl FiFieldHook {
    fn build_line_runs(
        palette: &'static ThemePalette,
        line_len: usize,
        local_marked: Option<Range<usize>>,
        font: &gpui::Font,
        color: Hsla,
    ) -> Vec<TextRun> {
        let mut runs = Vec::new();
        if let Some(m) = local_marked {
            let m_start = m.start.min(line_len);
            let m_end = m.end.min(line_len);
            if m_start > 0 {
                runs.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                runs.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(palette.fg).into(),
                    background_color: Some(rgba(palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(palette.term_cursor).into()),
                        thickness: px(border::THICK),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if line_len > m_end {
                runs.push(TextRun {
                    len: line_len - m_end,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
        } else {
            runs.push(TextRun {
                len: line_len,
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        runs
    }
}

impl gpui::Element for FiFieldHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<FiFieldPrepaint>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        if self.field != FiField::VisionText {
            style.size.height = px(space::S6U).into();
            return (window.request_layout(style, [], cx), ());
        }

        let is_empty = self.text.is_empty();
        let display: SharedString = if is_empty {
            self.placeholder.into()
        } else {
            self.text.clone().into()
        };
        let palette = self.palette;
        let marked = self.marked.clone();
        let layout_id =
            window.request_measured_layout(style, move |known, available, window, _| {
                let width = match known.width {
                    Some(w) => w.max(px(dim::legacy::D120)),
                    None => match available.width {
                        AvailableSpace::Definite(w) => w.max(px(dim::legacy::D120)),
                        AvailableSpace::MinContent => {
                            return size(px(0.0), px(VISION_MIN_CONTENT_HEIGHT_PX));
                        }
                        AvailableSpace::MaxContent => px(dim::legacy::D720),
                    },
                };
                let font = if is_empty {
                    gpui::font(type_scale::FONT_SANS)
                } else {
                    gpui::font(MONO_FONT_FAMILY)
                };
                let color: Hsla = if is_empty {
                    rgb(palette.fg4).into()
                } else {
                    rgb(palette.fg).into()
                };
                let local_marked = if is_empty { None } else { marked.clone() };
                let runs =
                    Self::build_line_runs(palette, display.len(), local_marked, &font, color);
                let line_height = px(VISION_LINE_HEIGHT_PX);
                let wrapped_h = window
                    .text_system()
                    .shape_text(
                        display.clone(),
                        px(type_scale::UI),
                        &runs,
                        Some(width),
                        None,
                    )
                    .map(|lines| {
                        lines
                            .iter()
                            .fold(px(0.0), |acc, l| acc + l.size(line_height).height)
                    })
                    .unwrap_or_else(|_| {
                        let count = display.split('\n').count().max(1) as f32;
                        px(count * VISION_LINE_HEIGHT_PX)
                    });
                let total_h = (wrapped_h + px(space::S2U)).max(px(VISION_MIN_CONTENT_HEIGHT_PX));
                size(width, total_h)
            });
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let is_multiline = self.field == FiField::VisionText;
        let line_height_px = if is_multiline {
            VISION_LINE_HEIGHT_PX
        } else {
            18.0
        };
        let font = if is_multiline && !self.text.is_empty() {
            gpui::font(MONO_FONT_FAMILY)
        } else {
            gpui::font(type_scale::FONT_SANS)
        };
        let ix = FactoryIncidentsPane::field_index(self.field);
        let wrap_width = bounds.size.width.max(px(dim::legacy::D120));
        let origin = gpui::point(bounds.left(), bounds.top() + px(space::S0_5U));

        if is_multiline {
            let is_empty = self.text.is_empty();
            let display: SharedString = if is_empty {
                self.placeholder.into()
            } else {
                self.text.clone().into()
            };
            let color: Hsla = if is_empty {
                rgb(self.palette.fg4).into()
            } else {
                rgb(self.palette.fg).into()
            };
            let local_marked = if is_empty {
                None
            } else {
                self.marked.as_ref().map(|m| {
                    let s = floor_char_boundary(&self.text, m.start);
                    let e = floor_char_boundary(&self.text, m.end);
                    s..e.max(s)
                })
            };
            let runs =
                Self::build_line_runs(self.palette, display.len(), local_marked, &font, color);
            let lines: Vec<WrappedLine> = window
                .text_system()
                .shape_text(display, px(type_scale::UI), &runs, Some(wrap_width), None)
                .map(|small| small.into_iter().collect())
                .unwrap_or_default();
            let caret_pos = if is_empty {
                origin
            } else {
                compute_wrapped_caret(
                    &self.text,
                    self.caret_utf8,
                    &lines,
                    origin,
                    px(line_height_px),
                )
            };
            let lines_for_pane = if is_empty { Vec::new() } else { lines.clone() };
            self.pane.update(cx, |pane, _| {
                pane.field_bounds[ix] = Some(bounds);
                pane.field_caret_pos[ix] = Some(caret_pos);
                pane.vision_wrapped_lines = lines_for_pane;
                pane.vision_text_origin = Some(origin);
            });
            return Some(FiFieldPrepaint {
                lines: FiFieldLines::Wrapped(lines),
                line_height_px,
                caret_pos,
                wrap_width,
                scroll_x: Pixels::ZERO,
            });
        }

        if self.text.is_empty() {
            let display: SharedString = self.placeholder.into();
            let color: Hsla = rgb(self.palette.fg4).into();
            let runs = Self::build_line_runs(self.palette, display.len(), None, &font, color);
            let shaped = window
                .text_system()
                .shape_line(display, px(type_scale::UI), &runs, None);
            self.pane.update(cx, |pane, _| {
                pane.field_bounds[ix] = Some(bounds);
                pane.field_caret_pos[ix] = Some(origin);
                pane.field_single_lines[ix] = None;
                pane.field_scroll_x[ix] = Pixels::ZERO;
            });
            return Some(FiFieldPrepaint {
                lines: FiFieldLines::Single(Box::new(shaped)),
                line_height_px,
                caret_pos: origin,
                wrap_width,
                scroll_x: Pixels::ZERO,
            });
        }

        let single_line = normalize_input_text(self.field, &self.text);
        let display: SharedString = single_line.clone().into();
        let color: Hsla = rgb(self.palette.fg).into();
        let local_marked = self.marked.as_ref().map(|m| {
            let s = floor_char_boundary(&single_line, m.start);
            let e = floor_char_boundary(&single_line, m.end);
            s..e.max(s)
        });
        let runs = Self::build_line_runs(self.palette, display.len(), local_marked, &font, color);
        let shaped = window
            .text_system()
            .shape_line(display, px(type_scale::UI), &runs, None);
        let cursor_utf8 = floor_char_boundary(&single_line, self.selected.end);
        let caret_x = shaped.x_for_index(cursor_utf8);
        let previous_scroll = self.pane.read(cx).field_scroll_x[ix];
        let scroll_x =
            single_line_scroll_x(previous_scroll, caret_x, shaped.width, bounds.size.width);
        let caret_pos = gpui::point(bounds.left() + caret_x - scroll_x, origin.y);
        let shaped_clone = shaped.clone();
        self.pane.update(cx, |pane, _| {
            pane.field_bounds[ix] = Some(bounds);
            pane.field_caret_pos[ix] = Some(caret_pos);
            pane.field_single_lines[ix] = Some(shaped_clone);
            pane.field_scroll_x[ix] = scroll_x;
        });
        Some(FiFieldPrepaint {
            lines: FiFieldLines::Single(Box::new(shaped)),
            line_height_px,
            caret_pos,
            wrap_width,
            scroll_x,
        })
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        if self.focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(state) = prepaint.take() {
                let origin = gpui::point(bounds.left(), bounds.top() + px(space::S0_5U));
                let line_height = px(state.line_height_px);
                let sel_color = rgba(self.palette.text_selection_bg);
                match state.lines {
                    FiFieldLines::Single(line) => {
                        let origin = gpui::point(origin.x - state.scroll_x, origin.y);
                        if self.focused
                            && !self.text.is_empty()
                            && self.selected.start < self.selected.end
                        {
                            let s0 = floor_char_boundary(&self.text, self.selected.start)
                                .min(line.len());
                            let s1 =
                                floor_char_boundary(&self.text, self.selected.end).min(line.len());
                            if s1 > s0 {
                                let x0 = origin.x + line.x_for_index(s0);
                                let x1 = origin.x + line.x_for_index(s1);
                                window.paint_quad(gpui::fill(
                                    Bounds::new(
                                        gpui::point(x0, origin.y),
                                        size((x1 - x0).max(px(space::S1U)), line_height),
                                    ),
                                    sel_color,
                                ));
                            }
                        }
                        let _ = line.paint(origin, line_height, window, cx);
                    }
                    FiFieldLines::Wrapped(lines) => {
                        if self.focused
                            && !self.text.is_empty()
                            && self.selected.start < self.selected.end
                        {
                            paint_wrapped_selection(
                                &self.text,
                                &self.selected,
                                &lines,
                                origin.x,
                                origin.y,
                                state.wrap_width,
                                line_height,
                                sel_color,
                                window,
                            );
                        }
                        let mut y = origin.y;
                        for line in &lines {
                            let _ = line.paint_background(
                                gpui::point(origin.x, y),
                                line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            let _ = line.paint(
                                gpui::point(origin.x, y),
                                line_height,
                                TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            y += line.size(line_height).height;
                        }
                    }
                }
                if self.caret_visible {
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            state.caret_pos,
                            size(px(FIELD_CARET_WIDTH_PX), px(space::legacy::PX18)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::ui_components::nara::NaraDisplayLang;
    #[test]
    fn stale_vision_save_reloads_only_when_back_on_same_project_and_keeps_new_drafts() {
        use super::{
            VisionReloadCheck, should_apply_vision_response, should_reload_after_stale_vision_save,
        };
        assert!(should_reload_after_stale_vision_save(
            Some("proj-a"),
            "proj-a"
        ));
        assert!(!should_reload_after_stale_vision_save(
            Some("proj-b"),
            "proj-a"
        ));
        assert!(!should_reload_after_stale_vision_save(None, "proj-a"));

        assert!(should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: false,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 3,
            current_save_gen: 3,
            shown: "",
            saved: "",
            incoming: "A 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: false,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 3,
            current_save_gen: 3,
            shown: "복귀 후 새 초안",
            saved: "",
            incoming: "A 저장본",
        }));
    }

    #[test]
    fn reconnect_reload_preserves_unsaved_vision_draft_and_reloads_empty_or_clean_state() {
        use super::takes_server_vision;
        assert!(!takes_server_vision(
            true,
            "미저장 초안",
            "기존 저장본",
            "서버 최신본"
        ));
        assert!(takes_server_vision(
            true,
            "기존 저장본",
            "기존 저장본",
            "서버 최신본"
        ));
        assert!(takes_server_vision(true, "", "", "서버 최신본"));
    }

    #[test]
    fn stale_budget_mutation_after_connection_invalidation_cannot_trigger_full_reload() {
        use super::{should_apply_autonomy_mutation_response, takes_server_vision};
        let gen_before_disconnect = 4_u64;
        let gen_after_invalidation = gen_before_disconnect.wrapping_add(1);
        assert!(!should_apply_autonomy_mutation_response(
            gen_after_invalidation,
            gen_before_disconnect,
            Some("proj-a"),
            "proj-a",
        ));
        assert!(should_apply_autonomy_mutation_response(
            gen_after_invalidation,
            gen_after_invalidation,
            Some("proj-a"),
            "proj-a",
        ));
        assert!(!should_apply_autonomy_mutation_response(
            gen_after_invalidation,
            gen_after_invalidation,
            Some("proj-b"),
            "proj-a",
        ));
        assert!(!takes_server_vision(
            true,
            "미저장 비전 초안",
            "기존 저장본",
            "서버 최신본",
        ));
    }

    #[test]
    fn an_event_reload_keeps_unsaved_vision_text_and_active_composition() {
        use super::{VisionReloadCheck, should_apply_vision_response, takes_server_vision};
        assert!(takes_server_vision(false, "초안", "저장본", "새 저장본"));
        assert!(takes_server_vision(true, "저장본", "저장본", "새 저장본"));
        assert!(!takes_server_vision(true, "초안", "저장본", "새 저장본"));
        assert!(!takes_server_vision(true, "저장본", "저장본", "저장본"));
        assert!(should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: false,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 2,
            current_save_gen: 2,
            shown: "저장본",
            saved: "저장본",
            incoming: "새 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: true,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 2,
            current_save_gen: 2,
            shown: "새 저장본",
            saved: "새 저장본",
            incoming: "이전 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: false,
            started_while_vision_saving: true,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 2,
            current_save_gen: 2,
            shown: "새 저장본",
            saved: "새 저장본",
            incoming: "이전 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: false,
            vision_saving: false,
            is_composing: true,
            captured_save_gen: 2,
            current_save_gen: 2,
            shown: "저장본",
            saved: "저장본",
            incoming: "새 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: false,
            vision_saving: true,
            is_composing: false,
            captured_save_gen: 2,
            current_save_gen: 2,
            shown: "저장본",
            saved: "저장본",
            incoming: "새 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: true,
            started_while_vision_saving: false,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 2,
            current_save_gen: 3,
            shown: "새 저장본",
            saved: "새 저장본",
            incoming: "이전 저장본",
        }));
        assert!(!should_apply_vision_response(VisionReloadCheck {
            preserve_vision: false,
            started_while_vision_saving: false,
            vision_saving: false,
            is_composing: false,
            captured_save_gen: 2,
            current_save_gen: 3,
            shown: "새 저장본",
            saved: "새 저장본",
            incoming: "이전 저장본",
        }));
    }

    #[test]
    fn spot_check_note_single_line_scroll_keeps_caret_and_last_glyph_visible() {
        use gpui::{Pixels, px};
        let caret_w = px(super::FIELD_CARET_WIDTH_PX);
        let viewport = px(320.0);
        let glyph = px(7.0);
        let chars = 240usize;
        let content = glyph * chars as f32;

        let at_end = super::single_line_scroll_x(Pixels::ZERO, content, content, viewport);
        assert!(at_end > Pixels::ZERO);
        let visible_caret = content - at_end;
        assert!(visible_caret >= Pixels::ZERO);
        assert!(visible_caret + caret_w <= viewport);
        let last_glyph_left = content - glyph - at_end;
        assert!(last_glyph_left >= Pixels::ZERO);

        let back_one = super::single_line_scroll_x(at_end, content - glyph, content, viewport);
        assert_eq!(back_one, at_end);

        let home = super::single_line_scroll_x(at_end, Pixels::ZERO, content, viewport);
        assert_eq!(home, Pixels::ZERO);

        let mid_caret = glyph * 120.0;
        let mid = super::single_line_scroll_x(home, mid_caret, content, viewport);
        assert!(mid_caret - mid >= Pixels::ZERO);
        assert!(mid_caret - mid + caret_w <= viewport);

        let short = glyph * 10.0;
        let shrunk = super::single_line_scroll_x(at_end, short, short, viewport);
        assert_eq!(shrunk, Pixels::ZERO);
    }

    #[test]
    fn spot_check_note_click_after_scroll_maps_to_scrolled_text_offset() {
        use gpui::{Pixels, px};
        assert_eq!(
            super::single_line_hit_x(px(60.0), px(40.0), px(500.0)),
            px(520.0)
        );
        assert_eq!(
            super::single_line_hit_x(px(60.0), px(40.0), Pixels::ZERO),
            px(20.0)
        );
        assert_eq!(
            super::single_line_hit_x(px(10.0), px(40.0), Pixels::ZERO),
            Pixels::ZERO
        );
    }

    #[test]
    fn analyze_vision_markdown_counts_sections_and_protected_globs() {
        let doc = "\
# Goals
- Ship reliable desktop parity
# Target users
- Operators
# Principles
- Zero silent failures
# Quality bar
- Tested
# Protected areas
- `server-rs/**`
- auth/*
";
        let summary = super::analyze_vision_markdown(doc);
        assert_eq!(summary.filled_sections, 4);
        assert!(!summary.has_out_of_scope);
        assert_eq!(
            summary.protected_globs,
            vec!["server-rs/**".to_string(), "auth/*".to_string()]
        );
    }

    #[test]
    fn analyze_vision_markdown_distinguishes_non_goals_and_out_of_scope_for_users() {
        let doc = "\
# Non-goals
- Do not rewrite backend
# Out of scope for users
- Enterprise billing
";
        let summary = super::analyze_vision_markdown(doc);
        assert!(summary.has_out_of_scope);
        assert!(!summary.has_goals);
        assert!(!summary.has_users);
        assert_eq!(summary.filled_sections, 1);
    }

    #[test]
    fn merge_vision_starter_template_preserves_existing_text_and_fills_missing_sections() {
        let (full, added_full) =
            super::merge_vision_starter_template("   \n ", NaraDisplayLang::Ko);
        assert_eq!(added_full, 5);
        assert_eq!(full, super::VISION_STARTER_TEMPLATE);
        assert_eq!(super::analyze_vision_markdown(&full).filled_sections, 5);

        let partial = "# Goals\n- 우리 팀만의 맞춤형 목표\n\n# Quality bar\n- 모든 테스트 통과";
        let (merged, added_partial) =
            super::merge_vision_starter_template(partial, NaraDisplayLang::Ko);
        assert_eq!(added_partial, 3);
        assert!(merged.contains("우리 팀만의 맞춤형 목표"));
        assert!(merged.contains("모든 테스트 통과"));
        let summary = super::analyze_vision_markdown(&merged);
        assert_eq!(summary.filled_sections, 5);
        assert!(summary.has_goals);
        assert!(summary.has_users);
        assert!(summary.has_principles);
        assert!(summary.has_out_of_scope);
        assert!(summary.has_quality_bar);

        let (unchanged, added_none) =
            super::merge_vision_starter_template(&merged, NaraDisplayLang::Ko);
        assert_eq!(added_none, 0);
        assert_eq!(unchanged, merged);
    }

    #[test]
    fn vision_starter_template_satisfies_all_five_required_sections() {
        let summary = super::analyze_vision_markdown(super::VISION_STARTER_TEMPLATE);
        assert_eq!(summary.filled_sections, 5);
        assert_eq!(summary.total_sections, 5);
        assert!(summary.has_goals);
        assert!(summary.has_users);
        assert!(summary.has_principles);
        assert!(summary.has_out_of_scope);
        assert!(summary.has_quality_bar);
        assert!(!summary.protected_globs.is_empty());
    }

    #[test]
    fn format_factory_error_maps_raw_http_json_and_transport_errors_to_plain_korean() {
        let raw_409 = r#"http error 409: {"error":{"code":"vision_required","message":"A non-empty VISION.md document is required before enabling software_factory or dark_factory mode"}}"#;
        let parsed = super::format_factory_error(raw_409, NaraDisplayLang::Ko);
        assert_eq!(parsed.kind, super::FactoryErrorKind::VisionRequired);
        assert!(parsed.message.contains("비전 문서"));
        assert!(!parsed.message.contains("http error"));
        assert!(!parsed.message.contains("409"));
        assert!(!parsed.message.contains("vision_required"));
        assert!(!parsed.message.contains('{'));

        let conflict = super::format_factory_error(
            r#"http error 409: {"error":{"code":"factory_revision_required","message":"stale"}}"#,
            NaraDisplayLang::Ko,
        );
        assert_eq!(conflict.kind, super::FactoryErrorKind::General);
        assert!(!conflict.message.contains("http error"));
        assert!(!conflict.message.contains("409"));

        let server_err = super::format_factory_error(
            "http error 500: internal server error",
            NaraDisplayLang::Ko,
        );
        assert_eq!(server_err.kind, super::FactoryErrorKind::General);
        assert!(!server_err.message.contains("500"));

        let net_err = super::format_factory_error(
            "error sending request: connection refused",
            NaraDisplayLang::Ko,
        );
        assert_eq!(net_err.kind, super::FactoryErrorKind::General);
        assert!(net_err.message.contains("로컬 서버"));

        let transport_err =
            super::format_factory_error("transport error: 연결 끊김", NaraDisplayLang::Ko);
        assert_eq!(transport_err.kind, super::FactoryErrorKind::General);
        assert!(transport_err.message.contains("로컬 서버"));
        assert!(!transport_err.message.contains("transport"));

        let raw_mixed_korean =
            super::format_factory_error("SQLITE_BUSY: 데이터베이스 잠김", NaraDisplayLang::Ko);
        assert_eq!(raw_mixed_korean.kind, super::FactoryErrorKind::General);
        assert!(!raw_mixed_korean.message.contains("SQLITE_BUSY"));

        let plain_ko =
            super::format_factory_error("활성 프로젝트를 먼저 선택해 주세요.", NaraDisplayLang::Ko);
        assert_eq!(plain_ko.kind, super::FactoryErrorKind::General);
        assert_eq!(plain_ko.message, "활성 프로젝트를 먼저 선택해 주세요.");

        let timestamp_ko =
            super::format_factory_error("14:00 이후 다시 시도해 주세요.", NaraDisplayLang::Ko);
        assert_eq!(timestamp_ko.kind, super::FactoryErrorKind::General);
        assert_eq!(timestamp_ko.message, "14:00 이후 다시 시도해 주세요.");
    }

    #[test]
    fn move_cursor_vertical_and_input_normalization_handle_korean_multibyte_and_crlf() {
        let doc = "# 목표\n- 첫째 줄입니다\n- 둘째\n";
        let line2_start = doc.find("- 첫째").unwrap();
        let line2_col3 = line2_start + "- 첫째".len();
        let moved_down = super::move_cursor_vertical(doc, line2_col3, 1);
        assert!(doc.is_char_boundary(moved_down));
        assert!(moved_down > line2_col3);
        let moved_up = super::move_cursor_vertical(doc, moved_down, -1);
        assert!(doc.is_char_boundary(moved_up));
        assert_eq!(moved_up, line2_col3);

        let moved_to_trailing_empty = super::move_cursor_vertical(doc, moved_down, 1);
        assert_eq!(moved_to_trailing_empty, doc.len());
        assert_eq!(super::move_cursor_vertical("", 0, 1), 0);

        assert_eq!(
            super::normalize_input_text(super::FiField::VisionText, "가\r\n나\r다"),
            "가\n나\n다"
        );
        assert_eq!(
            super::normalize_input_text(super::FiField::AdmitTitle, "가\r\n나\r다\n라"),
            "가 나 다 라"
        );
        assert_eq!(
            super::normalize_input_text(super::FiField::DailyBudgetUsd, "25\r\n"),
            "25"
        );
    }

    #[test]
    fn tab_for_field_isolates_inputs_per_tab() {
        assert_eq!(
            super::tab_for_field(super::FiField::AdmitWorkKey),
            super::FactoryIncidentsTab::Factory
        );
        assert_eq!(
            super::tab_for_field(super::FiField::AdmitTitle),
            super::FactoryIncidentsTab::Factory
        );
        assert_eq!(
            super::tab_for_field(super::FiField::DailyBudgetUsd),
            super::FactoryIncidentsTab::Factory
        );
        assert_eq!(
            super::tab_for_field(super::FiField::VisionText),
            super::FactoryIncidentsTab::Vision
        );
        assert_eq!(
            super::tab_for_field(super::FiField::IncidentSummary),
            super::FactoryIncidentsTab::Incidents
        );
        assert_eq!(
            super::tab_for_field(super::FiField::IncidentTarget),
            super::FactoryIncidentsTab::Incidents
        );
    }

    #[test]
    fn factory_stage_and_incident_badges_classify_statuses() {
        assert_eq!(
            super::factory_stage_badge("queued", NaraDisplayLang::Ko),
            ("대기 중", super::StatusTone::Idle)
        );
        assert_eq!(
            super::factory_stage_badge("ignored", NaraDisplayLang::Ko),
            ("무시됨", super::StatusTone::Idle)
        );
        assert_eq!(
            super::factory_stage_badge("IGNORED", NaraDisplayLang::Ko),
            ("무시됨", super::StatusTone::Idle)
        );
        assert_eq!(
            super::factory_worker_status_line(
                Some(&super::FactoryWorkerStatus {
                    attached: false,
                    reason: "build_disabled".to_string(),
                }),
                NaraDisplayLang::Ko
            ),
            Some(super::FACTORY_WORKER_DETACHED_KO)
        );
        assert_eq!(
            super::factory_stage_badge("merged", NaraDisplayLang::Ko),
            ("머지됨", super::StatusTone::Merged)
        );
        assert_eq!(
            super::factory_stage_badge("held", NaraDisplayLang::Ko),
            ("보류", super::StatusTone::Needs)
        );
        assert_eq!(
            super::factory_stage_badge("building", NaraDisplayLang::Ko).1,
            super::StatusTone::Running
        );
        assert_eq!(
            super::factory_loop_state_badge(None, NaraDisplayLang::Ko),
            ("대기 중", super::StatusTone::Idle)
        );
        assert_eq!(
            super::factory_loop_state_badge(Some(""), NaraDisplayLang::Ko),
            ("대기 중", super::StatusTone::Idle)
        );
        assert_eq!(
            super::factory_loop_state_badge(Some("idle"), NaraDisplayLang::Ko),
            ("대기 중", super::StatusTone::Idle)
        );
        assert_eq!(
            super::factory_loop_state_badge(Some("draining"), NaraDisplayLang::Ko),
            ("남은 작업 처리 중", super::StatusTone::Needs)
        );
        assert_eq!(
            super::factory_loop_state_badge(Some("paused"), NaraDisplayLang::Ko),
            ("일시정지", super::StatusTone::Needs)
        );
        assert_eq!(
            super::factory_loop_state_badge(Some("stopped"), NaraDisplayLang::Ko),
            ("정지됨", super::StatusTone::Failed)
        );
        assert_eq!(
            super::factory_loop_state_badge(Some("mystery"), NaraDisplayLang::Ko),
            ("확인 필요", super::StatusTone::Needs)
        );
        let verifying =
            super::factory_flow_steps(Some("verifying"), 5, 5, false, NaraDisplayLang::Ko);
        assert_eq!(verifying[0].state, super::PartState::Done);
        assert_eq!(verifying[1].state, super::PartState::Done);
        assert_eq!(verifying[2].state, super::PartState::Running);
        assert_eq!(verifying[2].owner, "검증 중");
        let done = super::factory_flow_steps(Some("verified"), 5, 5, false, NaraDisplayLang::Ko);
        assert_eq!(done[1].state, super::PartState::Done);
        assert_eq!(done[2].state, super::PartState::Done);
        assert_eq!(done[2].owner, "완료");
        let running = super::factory_flow_steps(Some("building"), 2, 5, false, NaraDisplayLang::Ko);
        assert_eq!(running[0].state, super::PartState::Idle);
        assert_eq!(running[1].state, super::PartState::Running);
        assert_eq!(running[2].state, super::PartState::Idle);
        let paused = super::factory_flow_steps(Some("paused"), 0, 5, true, NaraDisplayLang::Ko);
        assert_eq!(paused[0].state, super::PartState::Waiting);
        assert_eq!(paused[1].state, super::PartState::Waiting);
        assert_eq!(paused[2].state, super::PartState::Idle);
        let stopped = super::factory_flow_steps(Some("stopped"), 5, 5, false, NaraDisplayLang::Ko);
        assert_eq!(stopped[1].state, super::PartState::Failed);
        assert_eq!(stopped[2].state, super::PartState::Idle);
        assert_eq!(
            super::incident_action_badge("approve", NaraDisplayLang::Ko).1,
            super::StatusTone::Done
        );
        assert_eq!(
            super::incident_action_badge("report", NaraDisplayLang::Ko).1,
            super::StatusTone::Needs
        );
        assert_eq!(
            super::incident_action_badge("reassign", NaraDisplayLang::Ko),
            ("담당자 변경", super::StatusTone::Running)
        );
        assert_eq!(
            super::incident_action_badge("publish", NaraDisplayLang::Ko),
            ("게시됨", super::StatusTone::Merged)
        );

        let with_summary = super::IncidentRecordEntry {
            id: "inc-a".to_string(),
            action: "approve".to_string(),
            updated_at: "2026-12-07T00:00:00Z".to_string(),
            data: serde_json::json!({
                "summary": "Real incident summary",
                "target": "org/repo#9"
            }),
        };
        assert_eq!(
            super::FactoryIncidentsPane::incident_row_summary_text(
                &with_summary,
                NaraDisplayLang::Ko
            ),
            "Real incident summary · org/repo#9"
        );

        let with_title_only = super::IncidentRecordEntry {
            id: "inc-b".to_string(),
            action: "reassign".to_string(),
            updated_at: "2026-12-07T00:00:00Z".to_string(),
            data: serde_json::json!({ "summary": "   ", "title": "Title fallback" }),
        };
        assert_eq!(
            super::FactoryIncidentsPane::incident_row_summary_text(
                &with_title_only,
                NaraDisplayLang::Ko
            ),
            "Title fallback"
        );

        let empty_entry = super::IncidentRecordEntry {
            id: "inc-c".to_string(),
            action: "report".to_string(),
            updated_at: "2026-12-07T00:00:00Z".to_string(),
            data: serde_json::json!({}),
        };
        assert_eq!(
            super::FactoryIncidentsPane::incident_row_summary_text(
                &empty_entry,
                NaraDisplayLang::Ko
            ),
            "요약 없음"
        );
    }

    #[test]
    fn vision_editor_cmd_z_restores_text_and_selection_and_bounds_history() {
        let mut editor = super::VisionEditorState::new();
        editor.reset("# 목표\n초안");
        editor.replace_text_in_range(None, " 수정");
        assert_eq!(editor.text(), "# 목표\n초안 수정");

        editor.apply_full_text_edit("# 목표\n전체 교체");
        assert_eq!(editor.text(), "# 목표\n전체 교체");

        assert_eq!(
            editor.handle_keystroke("z", true, false),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.text(), "# 목표\n초안 수정");

        assert_eq!(
            editor.handle_keystroke("z", true, false),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.text(), "# 목표\n초안");

        assert!(!editor.undo());

        for ix in 0..(super::MAX_VISION_UNDO_STEPS + 10) {
            editor.replace_text_in_range(None, &format!("{ix}"));
        }
        let mut undone = 0usize;
        while editor.undo() {
            undone += 1;
        }
        assert_eq!(undone, super::MAX_VISION_UNDO_STEPS);
    }

    #[test]
    fn vision_editor_cmd_s_requests_save_only_when_not_composing() {
        let mut editor = super::VisionEditorState::new();
        editor.reset("# 목표\n- 빠른 저장");
        assert_eq!(
            editor.handle_keystroke("s", true, false),
            super::VisionKeyOutcome::SaveRequested
        );
        assert_eq!(
            editor.handle_keystroke("s", true, true),
            super::VisionKeyOutcome::Ignored
        );
    }

    #[test]
    fn vision_editor_cmd_left_right_and_shift_selection_handle_multiline_korean_utf8() {
        let doc = "# 목표\n첫째 줄입니다\n둘째 줄";
        let mut editor = super::VisionEditorState::new();
        editor.reset(doc);

        let line2_start = doc.find("첫째").unwrap();
        let line2_mid = line2_start + "첫째 ".len();
        let line2_end = line2_start + "첫째 줄입니다".len();
        editor.set_cursor_utf8(line2_mid);

        assert_eq!(super::line_start_utf8(doc, line2_mid), line2_start);
        assert_eq!(super::line_end_utf8(doc, line2_mid), line2_end);

        assert_eq!(
            editor.handle_keystroke("left", true, false),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.caret_utf8(), line2_start);
        assert_eq!(editor.selected_range(), line2_start..line2_start);

        assert_eq!(
            editor.handle_keystroke("right", true, false),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.caret_utf8(), line2_end);

        assert_eq!(
            editor.handle_keystroke("left", true, true),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.selected_text().as_deref(), Some("첫째 줄입니다"));
        assert!(editor.is_selection_reversed());

        editor.set_cursor_utf8(line2_start);
        assert_eq!(
            editor.handle_keystroke("right", false, true),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(
            editor.handle_keystroke("right", false, true),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.selected_text().as_deref(), Some("첫째"));
        assert!(!editor.is_selection_reversed());

        assert_eq!(
            editor.handle_keystroke("left", false, true),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.selected_text().as_deref(), Some("첫"));

        assert_eq!(
            editor.handle_keystroke("down", false, true),
            super::VisionKeyOutcome::Handled
        );
        let down_sel = editor.selected_text().unwrap_or_default();
        assert!(down_sel.starts_with("첫째 줄입니다\n둘"));

        assert_eq!(
            editor.handle_keystroke("up", false, true),
            super::VisionKeyOutcome::Handled
        );
        assert_eq!(editor.selected_text().as_deref(), Some("첫"));

        editor.backspace();
        assert_eq!(editor.text(), "# 목표\n째 줄입니다\n둘째 줄");
        assert!(editor.undo());
        assert_eq!(editor.text(), doc);
        assert_eq!(editor.selected_text().as_deref(), Some("첫"));
    }

    #[test]
    fn vision_editor_ime_composition_guard_blocks_shortcuts_and_preserves_undo_baseline() {
        let mut editor = super::VisionEditorState::new();
        editor.reset("안녕");
        editor.replace_and_mark_text_in_range(None, "ㅎ", None);
        editor.replace_and_mark_text_in_range(None, "하", None);
        assert!(editor.is_composing());
        assert_eq!(editor.text(), "안녕하");

        for (key, primary, shift) in [
            ("z", true, false),
            ("s", true, false),
            ("left", true, false),
            ("right", true, false),
            ("left", false, true),
            ("right", false, true),
            ("up", false, true),
            ("down", false, true),
            ("backspace", false, false),
            ("delete", false, false),
            ("enter", false, false),
        ] {
            assert_eq!(
                editor.handle_keystroke(key, primary, shift),
                super::VisionKeyOutcome::Ignored
            );
        }
        assert!(editor.is_composing());
        assert_eq!(editor.text(), "안녕하");
        assert!(editor.marked_range().is_some());

        editor.replace_text_in_range(None, "한");
        assert!(!editor.is_composing());
        assert_eq!(editor.text(), "안녕한");

        assert!(editor.undo());
        assert_eq!(editor.text(), "안녕");
    }

    #[test]
    fn vision_save_guard_blocks_reentrancy_and_reconciles_exact_submitted_snapshot() {
        assert!(super::can_start_vision_save(false, false, false, false));
        assert!(!super::can_start_vision_save(true, false, false, false));
        assert!(!super::can_start_vision_save(false, true, false, false));
        assert!(!super::can_start_vision_save(false, false, true, false));
        assert!(!super::can_start_vision_save(false, false, false, true));

        let mut vision_raw = "기존 내용".to_string();
        let switched = super::reconcile_vision_save_success(
            2,
            1,
            Some("proj-b"),
            "proj-a",
            "A 저장본",
            "B 편집본",
            &mut vision_raw,
            NaraDisplayLang::Ko,
        );
        assert_eq!(switched, None);
        assert_eq!(vision_raw, "기존 내용");

        let switched_back_aba = super::reconcile_vision_save_success(
            3,
            1,
            Some("proj-a"),
            "proj-a",
            "A 구 저장본",
            "A 새로 불러온 본문",
            &mut vision_raw,
            NaraDisplayLang::Ko,
        );
        assert_eq!(switched_back_aba, None);
        assert_eq!(vision_raw, "기존 내용");

        let with_newer_edit = super::reconcile_vision_save_success(
            3,
            3,
            Some("proj-a"),
            "proj-a",
            "A 저장본",
            "A 저장본 + 추가 입력",
            &mut vision_raw,
            NaraDisplayLang::Ko,
        );
        assert!(with_newer_edit.is_some());
        assert_eq!(vision_raw, "A 저장본");

        let exact_match = super::reconcile_vision_save_success(
            4,
            4,
            Some("proj-a"),
            "proj-a",
            "A 최종본",
            "A 최종본",
            &mut vision_raw,
            NaraDisplayLang::Ko,
        );
        assert_eq!(exact_match, Some("비전 문서를 저장했습니다."));
        assert_eq!(vision_raw, "A 최종본");

        let mut in_flight = std::collections::HashSet::new();
        in_flight.insert("proj-a".to_string());
        assert!(super::is_project_vision_save_in_flight(
            false,
            Some("proj-a"),
            &in_flight
        ));
        assert!(!super::can_start_vision_save(
            false,
            false,
            super::is_project_vision_save_in_flight(false, Some("proj-a"), &in_flight),
            false
        ));
        assert!(!super::is_project_vision_save_in_flight(
            false,
            Some("proj-b"),
            &in_flight
        ));
        assert!(super::can_start_vision_save(
            false,
            false,
            super::is_project_vision_save_in_flight(false, Some("proj-b"), &in_flight),
            false
        ));
        in_flight.remove("proj-a");
        assert!(super::can_start_vision_save(
            false,
            false,
            super::is_project_vision_save_in_flight(false, Some("proj-a"), &in_flight),
            false
        ));
    }

    #[test]
    fn vision_conflict_keeps_rev_until_user_resolves_keep_or_replace() {
        let mut conflict = None;
        let mut rev = Some("rev-1".to_string());
        let mut raw = "초기 문서".to_string();
        let latest = super::ProjectVisionResponse {
            project_id: "proj-a".to_string(),
            vision: serde_json::Value::String("원격 최신 문서".to_string()),
            exists: Some(true),
            rev: Some("rev-2".to_string()),
            ..Default::default()
        };

        super::record_vision_conflict(&mut conflict, latest.clone());
        assert!(conflict.is_some());
        assert_eq!(rev.as_deref(), Some("rev-1"));
        assert_eq!(raw, "초기 문서");
        assert_eq!(
            super::format_vision_conflict_preview(&latest, NaraDisplayLang::Ko),
            "원격 최신 문서"
        );
        let empty = super::ProjectVisionResponse {
            vision: serde_json::Value::String("   ".to_string()),
            ..Default::default()
        };
        assert_eq!(
            super::format_vision_conflict_preview(&empty, NaraDisplayLang::Ko),
            "(비어 있음)"
        );
        let long = super::ProjectVisionResponse {
            vision: serde_json::Value::String(
                "가".repeat(super::VISION_CONFLICT_PREVIEW_CHARS + 20),
            ),
            ..Default::default()
        };
        assert!(
            super::format_vision_conflict_preview(&long, NaraDisplayLang::Ko).contains("… 외 20자")
        );

        let keep_draft =
            super::resolve_vision_conflict_state(&mut conflict, &mut rev, &mut raw, false);
        assert_eq!(keep_draft.as_deref(), Some(""));
        assert!(conflict.is_none());
        assert_eq!(rev.as_deref(), Some("rev-2"));
        assert_eq!(raw, "원격 최신 문서");

        super::record_vision_conflict(&mut conflict, latest);
        let replace = super::resolve_vision_conflict_state(&mut conflict, &mut rev, &mut raw, true);
        assert_eq!(replace.as_deref(), Some("원격 최신 문서"));
        assert!(conflict.is_none());
        assert_eq!(rev.as_deref(), Some("rev-2"));
        assert_eq!(raw, "원격 최신 문서");
    }

    #[test]
    fn daily_budget_payload_builder_preserves_other_limits_fields_and_updates_or_clears_only_budget()
     {
        let existing = serde_json::json!({
            "trustedAuthors": ["alice", "bob"],
            "protectedPaths": ["secrets/**", "billing/**"],
            "intakeBatchLimit": 7,
            "maxConcurrentBuilds": 2,
            "maxOpenPrs": 4,
            "itemBudgetUsd": 3.5,
            "consecutiveFailureLimit": 5,
            "maxReviewableLines": 800,
            "maxReviewableFiles": 30,
            "ciGraceSeconds": 900,
            "mainCiWatchSeconds": 3600,
            "maxFixAttempts": 1,
            "specApproval": true,
            "autoMerge": false,
            "allowDeploy": true,
            "unknownLegacyKey": "strip-me"
        });

        let saved_payload = super::build_autonomy_payload_with_budget(
            super::FactoryAutonomyMode::Manual,
            Some(&existing),
            Some(25.0),
        )
        .expect("valid budget payload");
        assert_eq!(saved_payload["mode"], "manual");
        let saved_limits = &saved_payload["limits"];
        assert_eq!(saved_limits["dailyBudgetUsd"], serde_json::json!(25.0));
        assert_eq!(
            saved_limits["trustedAuthors"],
            serde_json::json!(["alice", "bob"])
        );
        assert_eq!(
            saved_limits["protectedPaths"],
            serde_json::json!(["secrets/**", "billing/**"])
        );
        assert_eq!(saved_limits["intakeBatchLimit"], serde_json::json!(7));
        assert_eq!(saved_limits["maxConcurrentBuilds"], serde_json::json!(2));
        assert_eq!(saved_limits["maxOpenPrs"], serde_json::json!(4));
        assert_eq!(saved_limits["itemBudgetUsd"], serde_json::json!(3.5));
        assert_eq!(
            saved_limits["consecutiveFailureLimit"],
            serde_json::json!(5)
        );
        assert_eq!(saved_limits["maxReviewableLines"], serde_json::json!(800));
        assert_eq!(saved_limits["maxReviewableFiles"], serde_json::json!(30));
        assert_eq!(saved_limits["ciGraceSeconds"], serde_json::json!(900));
        assert_eq!(saved_limits["mainCiWatchSeconds"], serde_json::json!(3600));
        assert_eq!(saved_limits["maxFixAttempts"], serde_json::json!(1));
        assert_eq!(saved_limits["specApproval"], serde_json::json!(true));
        assert!(saved_limits.get("autoMerge").is_none());
        assert!(saved_limits.get("allowDeploy").is_none());
        assert!(saved_limits.get("unknownLegacyKey").is_none());

        let cleared_payload = super::build_autonomy_payload_with_budget(
            super::FactoryAutonomyMode::Assisted,
            Some(saved_limits),
            None,
        )
        .expect("clear budget payload");
        assert_eq!(cleared_payload["mode"], "assisted");
        let cleared_obj = cleared_payload["limits"]
            .as_object()
            .expect("limits object");
        assert!(!cleared_obj.contains_key("dailyBudgetUsd"));
        assert_eq!(
            cleared_obj["trustedAuthors"],
            serde_json::json!(["alice", "bob"])
        );
        assert_eq!(
            cleared_obj["protectedPaths"],
            serde_json::json!(["secrets/**", "billing/**"])
        );
        assert_eq!(cleared_obj["intakeBatchLimit"], serde_json::json!(7));

        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                super::build_autonomy_payload_with_budget(
                    super::FactoryAutonomyMode::Manual,
                    Some(&existing),
                    Some(bad),
                ),
                None
            );
        }

        let factory_mode_payload = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(saved_limits),
        );
        assert_eq!(factory_mode_payload["mode"], "software_factory");
        assert_eq!(
            factory_mode_payload["limits"]["dailyBudgetUsd"],
            serde_json::json!(25.0)
        );
        assert_eq!(
            factory_mode_payload["limits"]["trustedAuthors"],
            serde_json::json!(["alice", "bob"])
        );
        assert_eq!(
            factory_mode_payload["limits"]["protectedPaths"],
            serde_json::json!(["secrets/**", "billing/**"])
        );
        assert_eq!(
            factory_mode_payload["limits"]["intakeBatchLimit"],
            serde_json::json!(7)
        );
    }

    #[test]
    fn daily_budget_validation_mirrors_core_rule_and_clear_gating() {
        assert_eq!(
            super::parse_daily_budget_input(""),
            super::DailyBudgetInputState::Empty
        );
        assert_eq!(
            super::parse_daily_budget_input("   "),
            super::DailyBudgetInputState::Empty
        );
        for invalid in ["0", "-0", "-1", "NaN", "nan", "abc", "1e309", "inf", "-inf"] {
            assert_eq!(
                super::parse_daily_budget_input(invalid),
                super::DailyBudgetInputState::Invalid,
                "expected invalid for {invalid:?}"
            );
        }
        assert_eq!(
            super::parse_daily_budget_input("25"),
            super::DailyBudgetInputState::Valid(25.0)
        );
        assert_eq!(
            super::parse_daily_budget_input("0.5"),
            super::DailyBudgetInputState::Valid(0.5)
        );
        assert_eq!(
            super::parse_daily_budget_input(" 12.75 "),
            super::DailyBudgetInputState::Valid(12.75)
        );

        assert_eq!(super::saved_daily_budget_usd(None), None);
        assert_eq!(
            super::saved_daily_budget_usd(Some(&serde_json::json!({}))),
            None
        );
        assert_eq!(
            super::saved_daily_budget_usd(Some(&serde_json::json!({ "dailyBudgetUsd": 0 }))),
            None
        );
        assert_eq!(
            super::saved_daily_budget_usd(Some(&serde_json::json!({ "dailyBudgetUsd": -1 }))),
            None
        );
        assert_eq!(
            super::saved_daily_budget_usd(Some(&serde_json::json!({ "dailyBudgetUsd": "25" }))),
            None
        );
        assert_eq!(
            super::saved_daily_budget_usd(Some(&serde_json::json!({ "dailyBudgetUsd": 25 }))),
            Some(25.0)
        );
        assert_eq!(
            super::saved_daily_budget_usd(Some(&serde_json::json!({ "dailyBudgetUsd": 0.5 }))),
            Some(0.5)
        );

        for mode in super::FactoryAutonomyMode::ALL {
            assert!(super::can_save_daily_budget(
                super::DailyBudgetInputState::Valid(25.0),
                mode,
                false
            ));
            assert!(!super::can_save_daily_budget(
                super::DailyBudgetInputState::Valid(25.0),
                mode,
                true
            ));
            assert!(!super::can_save_daily_budget(
                super::DailyBudgetInputState::Invalid,
                mode,
                false
            ));
        }
        assert!(super::can_save_daily_budget(
            super::DailyBudgetInputState::Empty,
            super::FactoryAutonomyMode::Manual,
            false
        ));
        assert!(super::can_save_daily_budget(
            super::DailyBudgetInputState::Empty,
            super::FactoryAutonomyMode::Assisted,
            false
        ));
        assert!(!super::can_save_daily_budget(
            super::DailyBudgetInputState::Empty,
            super::FactoryAutonomyMode::SoftwareFactory,
            false
        ));
        assert!(!super::can_save_daily_budget(
            super::DailyBudgetInputState::Empty,
            super::FactoryAutonomyMode::DarkFactory,
            false
        ));
        assert!(!super::can_submit_daily_budget(
            super::DailyBudgetInputState::Valid(25.0),
            None,
            true,
            false
        ));
        assert!(!super::can_submit_daily_budget(
            super::DailyBudgetInputState::Valid(25.0),
            Some(super::FactoryAutonomyMode::Manual),
            false,
            false
        ));
        assert!(super::can_submit_daily_budget(
            super::DailyBudgetInputState::Valid(25.0),
            Some(super::FactoryAutonomyMode::Manual),
            true,
            false
        ));
        assert_eq!(super::format_daily_budget_input(Some(25.0)), "25");
        assert_eq!(super::format_daily_budget_input(Some(0.5)), "0.5");
        assert_eq!(super::format_daily_budget_input(None), "");
        assert_eq!(super::format_daily_budget_input(Some(0.0)), "");
    }

    #[test]
    fn factory_mode_buttons_gate_on_valid_saved_budget() {
        for invalid_budget in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
        ] {
            assert!(super::is_autonomy_mode_button_enabled(
                super::FactoryAutonomyMode::Manual,
                invalid_budget,
                false
            ));
            assert!(super::is_autonomy_mode_button_enabled(
                super::FactoryAutonomyMode::Assisted,
                invalid_budget,
                false
            ));
            assert!(!super::is_autonomy_mode_button_enabled(
                super::FactoryAutonomyMode::SoftwareFactory,
                invalid_budget,
                false
            ));
            assert!(!super::is_autonomy_mode_button_enabled(
                super::FactoryAutonomyMode::DarkFactory,
                invalid_budget,
                false
            ));
        }

        for valid_budget in [Some(25.0), Some(0.5)] {
            for mode in super::FactoryAutonomyMode::ALL {
                assert!(super::is_autonomy_mode_button_enabled(
                    mode,
                    valid_budget,
                    false
                ));
                assert!(!super::is_autonomy_mode_button_enabled(
                    mode,
                    valid_budget,
                    true
                ));
            }
        }
    }

    #[test]
    fn format_factory_error_maps_409_daily_budget_required_and_keeps_other_errors() {
        let json_409 = super::format_factory_error(
            r#"http error 409: {"error":{"code":"daily_budget_required","message":"A positive dailyBudgetUsd limit is required before enabling software_factory or dark_factory mode"}}"#,
            NaraDisplayLang::Ko,
        );
        assert_eq!(json_409.kind, super::FactoryErrorKind::General);
        assert_eq!(
            json_409.message,
            "일일 예산이 없어 공장 모드를 켤 수 없어요."
        );

        let flat_409 = super::format_factory_error(
            r#"http error 409: {"code":"daily_budget_required"}"#,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            flat_409.message,
            "일일 예산이 없어 공장 모드를 켤 수 없어요."
        );

        let short_409 =
            super::format_factory_error("409 daily_budget_required", NaraDisplayLang::Ko);
        assert_eq!(
            short_409.message,
            "일일 예산이 없어 공장 모드를 켤 수 없어요."
        );

        let other_409 = super::format_factory_error(
            r#"http error 409: {"error":{"code":"factory_disabled","message":"Dark Factory is disabled"}}"#,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            other_409.conflict,
            Some(super::FactoryConflictKind::FactoryDisabled)
        );
        assert_ne!(
            other_409.message,
            "일일 예산이 없어 공장 모드를 켤 수 없어요."
        );
        assert!(other_409.message.contains("전역 설정"));

        let unknown_409 = super::format_factory_error(
            r#"http error 409: {"error":{"code":"some_future_conflict","message":"conflict"}}"#,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            unknown_409.conflict,
            Some(super::FactoryConflictKind::Other)
        );
        assert!(unknown_409.message.contains("새로고침"));

        let non_409 = super::format_factory_error(
            r#"http error 500: {"error":{"code":"daily_budget_required"}}"#,
            NaraDisplayLang::Ko,
        );
        assert_ne!(
            non_409.message,
            "일일 예산이 없어 공장 모드를 켤 수 없어요."
        );
        assert!(non_409.message.contains("서버"));
    }

    #[test]
    fn resolve_factory_item_title_falls_back_on_empty_or_whitespace_title() {
        let with_empty_title = serde_json::json!({
            "title": "   ",
            "issue": { "title": "Issue fallback title" }
        });
        assert_eq!(
            super::resolve_factory_item_title(&with_empty_title, "issue:acme/demo#1"),
            "Issue fallback title"
        );

        let with_both_blank = serde_json::json!({
            "title": "",
            "issue": { "title": "\t\n" }
        });
        assert_eq!(
            super::resolve_factory_item_title(&with_both_blank, "issue:acme/demo#2"),
            "issue:acme/demo#2"
        );

        let with_direct_title = serde_json::json!({
            "title": "Direct item title",
            "issue": { "title": "Issue fallback title" }
        });
        assert_eq!(
            super::resolve_factory_item_title(&with_direct_title, "issue:acme/demo#3"),
            "Direct item title"
        );
    }

    #[test]
    fn should_apply_admit_response_rejects_aba_stale_generation() {
        assert!(super::should_apply_admit_response(
            3,
            3,
            Some("proj-a"),
            "proj-a"
        ));
        assert!(!super::should_apply_admit_response(
            5,
            3,
            Some("proj-a"),
            "proj-a"
        ));
        assert!(!super::should_apply_admit_response(
            3,
            3,
            Some("proj-b"),
            "proj-a"
        ));
        assert!(!super::should_apply_admit_response(3, 3, None, "proj-a"));
    }

    #[test]
    fn format_daily_spend_summary_ko_formats_budget_and_rejects_invalid_inputs() {
        assert_eq!(
            super::format_daily_spend_summary(None, Some(25.0), NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(-0.01), Some(25.0), NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(f64::NAN), Some(25.0), NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(f64::INFINITY), Some(25.0), NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(0.0), None, NaraDisplayLang::Ko).as_deref(),
            Some("오늘 사용 $0.00")
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(-0.0), Some(25.0), NaraDisplayLang::Ko)
                .as_deref(),
            Some("오늘 사용 $0.00 / $25.00")
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(-0.0), None, NaraDisplayLang::Ko).as_deref(),
            Some("오늘 사용 $0.00")
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(12.5), Some(25.0), NaraDisplayLang::Ko)
                .as_deref(),
            Some("오늘 사용 $12.50 / $25.00")
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(22.5), Some(20.0), NaraDisplayLang::Ko)
                .as_deref(),
            Some("오늘 사용 $22.50 / $20.00")
        );
        assert_eq!(
            super::format_daily_spend_summary(Some(7.25), Some(0.0), NaraDisplayLang::Ko)
                .as_deref(),
            Some("오늘 사용 $7.25")
        );
    }

    #[test]
    fn format_factory_error_classifies_structured_409_conflict_taxonomy() {
        let cases = [
            (
                "vision_required",
                super::FactoryErrorKind::VisionRequired,
                super::FactoryConflictKind::VisionRequired,
                false,
            ),
            (
                "daily_budget_required",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::DailyBudgetRequired,
                false,
            ),
            (
                "auto_merge_unavailable",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::AutoMergeUnavailable,
                false,
            ),
            (
                "drain_unavailable",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::DrainUnavailable,
                false,
            ),
            (
                "factory_disabled",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::FactoryDisabled,
                false,
            ),
            (
                "factory_loop_not_active",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::FactoryLoopNotActive,
                false,
            ),
            (
                "not_dark_factory_mode",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::NotDarkFactoryMode,
                false,
            ),
            (
                "host_boot_hold",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::HostBootHold,
                false,
            ),
            (
                "factory_global_kill_switch_active",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::GlobalKillSwitchActive,
                false,
            ),
            (
                "project_kill_switch_active",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::ProjectKillSwitchActive,
                false,
            ),
            (
                "factory_revision_required",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::RevisionConflict,
                true,
            ),
            (
                "factory_revision_conflict",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::RevisionConflict,
                true,
            ),
            (
                "factory_item_rev_mismatch",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::RevisionConflict,
                true,
            ),
            (
                "factory_item_work_key_exists",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::DuplicateItem,
                false,
            ),
            (
                "factory_item_origin_exists",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::DuplicateItem,
                false,
            ),
            (
                "factory_item_exists",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::DuplicateItem,
                false,
            ),
            (
                "unrecognized_future_code",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::Other,
                true,
            ),
            (
                "no_open_pr",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::NoOpenPr,
                false,
            ),
            (
                "live_run_active",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::LiveRunActive,
                true,
            ),
            (
                "unconfirmed_build_run",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::UnconfirmedBuildRun,
                true,
            ),
            (
                "terminal_factory_item",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::TerminalItem,
                false,
            ),
            (
                "resume_required",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::ResumeRequired,
                false,
            ),
            (
                "invalid_factory_transition",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::InvalidTransition,
                true,
            ),
            (
                "spec_changed",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::SpecChanged,
                true,
            ),
            (
                "spec_not_pending",
                super::FactoryErrorKind::General,
                super::FactoryConflictKind::SpecNotPending,
                true,
            ),
        ];

        for (code, expected_kind, expected_conflict, expected_reload) in cases {
            let raw = format!(
                r#"http error 409: {{"error":{{"code":"{code}","message":"raw server message"}}}}"#
            );
            let parsed = super::format_factory_error(&raw, NaraDisplayLang::Ko);
            assert_eq!(parsed.kind, expected_kind, "code={code}");
            assert_eq!(parsed.conflict, Some(expected_conflict), "code={code}");
            assert_eq!(
                expected_conflict.should_offer_reload(),
                expected_reload,
                "reload mismatch code={code}"
            );
            assert!(!parsed.message.is_empty(), "code={code}");
            assert!(!parsed.message.contains("http error"), "code={code}");
            assert!(!parsed.message.contains("409"), "code={code}");
            assert!(!parsed.message.contains(code), "code={code}");
            assert!(!parsed.message.contains('{'), "code={code}");
            assert!(
                !expected_conflict.title(NaraDisplayLang::Ko).is_empty(),
                "empty title for code={code}"
            );
        }

        let no_open_pr = super::format_factory_error(
            r#"http error 409: {"error":{"code":"no_open_pr","message":"Item x has no open PR"}}"#,
            NaraDisplayLang::Ko,
        );
        let live_run = super::format_factory_error(
            r#"http error 409: {"error":{"code":"live_run_active","message":"cannot retry"}}"#,
            NaraDisplayLang::Ko,
        );
        let terminal = super::format_factory_error(
            r#"http error 409: {"error":{"code":"terminal_factory_item","message":"terminal"}}"#,
            NaraDisplayLang::Ko,
        );
        let spec_changed = super::format_factory_error(
            r#"http error 409: {"error":{"code":"spec_changed","message":"stale version"}}"#,
            NaraDisplayLang::Ko,
        );
        let spec_not_pending = super::format_factory_error(
            r#"http error 409: {"error":{"code":"spec_not_pending","message":"not pending"}}"#,
            NaraDisplayLang::Ko,
        );
        assert_ne!(no_open_pr.message, live_run.message);
        assert_ne!(no_open_pr.message, terminal.message);
        assert_ne!(live_run.message, terminal.message);
        assert_ne!(spec_changed.message, spec_not_pending.message);
    }

    #[test]
    fn spec_approval_helpers_and_digest_summary_match_wire_contract() {
        use serde_json::json;
        assert!(!super::saved_spec_approval_enabled(None));
        let limits = json!({ "dailyBudgetUsd": 25.0, "specApproval": true });
        assert!(super::saved_spec_approval_enabled(Some(&limits)));
        let updated = super::build_autonomy_payload_with_spec_approval(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&limits),
            false,
        );
        assert_eq!(updated["mode"], "software_factory");
        assert_eq!(updated["limits"]["dailyBudgetUsd"], 25.0);
        assert_eq!(updated["limits"]["specApproval"], false);

        let pending_item = super::FactoryItemRecord {
            id: "fi-1".to_string(),
            stage: "building".to_string(),
            work_key: "issue:1".to_string(),
            item: json!({ "specApproval": { "state": "pending" } }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_spec_approval_badge(&pending_item, NaraDisplayLang::Ko),
            Some(("계획 승인 대기", super::StatusTone::Needs))
        );
        let changes_item = super::FactoryItemRecord {
            id: "fi-2".to_string(),
            stage: "building".to_string(),
            work_key: "issue:2".to_string(),
            item: json!({ "specApproval": { "state": "changes_requested" } }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_spec_approval_badge(&changes_item, NaraDisplayLang::Ko),
            Some(("계획 수정 요청", super::StatusTone::Failed))
        );
        let approved_item = super::FactoryItemRecord {
            id: "fi-3".to_string(),
            stage: "building".to_string(),
            work_key: "issue:3".to_string(),
            item: json!({ "specApproval": { "state": "approved" } }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_spec_approval_badge(&approved_item, NaraDisplayLang::Ko),
            Some(("계획 승인됨", super::StatusTone::Done))
        );

        let digest = desk_protocol::FactoryDigestRecord {
            id: "dig-1".to_string(),
            day: "2026-12-07".to_string(),
            digest: json!({
                "shipped": [{ "itemId": "1", "title": "Auth flow" }],
                "waiting": [{ "itemId": "2", "title": "Digest UI" }],
                "rejected": [{ "itemId": "3", "title": "Old draft", "stage": "rejected" }],
                "totalItems": 3
            }),
            created_at: "2026-12-07T12:00:00Z".to_string(),
        };
        let summary = super::summarize_factory_digest(&digest, NaraDisplayLang::Ko);
        assert_eq!(summary.day, "2026-12-07");
        assert_eq!(summary.shipped_count, 1);
        assert_eq!(summary.waiting_count, 1);
        assert_eq!(summary.rejected_count, 1);
        assert_eq!(summary.total_items, 3);
        assert_eq!(summary.highlights.len(), 3);
        assert!(summary.summary_text.contains("완료 1건"));
        assert!(summary.summary_text.contains("진행·대기 1건"));
        assert!(summary.summary_text.contains("제외·실패 1건"));
    }

    #[test]
    fn stage_duration_formatter_and_scorecard_deserialization() {
        assert_eq!(super::format_factory_duration_ms(450), "450ms");
        assert_eq!(super::format_factory_duration_ms(4200), "4.2s");
        assert_eq!(super::format_factory_duration_ms(95_000), "1m 35s");
        assert_eq!(super::format_factory_duration_ms(3_900_000), "1h 5m");

        let parsed: desk_protocol::FactoryScorecard = serde_json::from_value(serde_json::json!({
            "projectId": "p1",
            "days": 30,
            "finished": 2,
            "merged": 2,
            "stageDurations": [
                {
                    "stage": "building",
                    "itemCount": 2,
                    "totalDurationMs": 120000,
                    "avgDurationMs": 60000,
                    "medianDurationMs": 60000,
                    "maxDurationMs": 90000
                }
            ]
        }))
        .expect("parse scorecard");
        assert_eq!(parsed.stage_durations.len(), 1);
        assert_eq!(parsed.stage_durations[0].stage, "building");
        assert_eq!(parsed.stage_durations[0].median_duration_ms, 60_000);
    }

    #[test]
    fn draft_detail_404_preserves_selection_and_maps_errors() {
        let (detail, err) = super::resolve_draft_detail_outcome(
            Err((Some(404), "not found".to_string())),
            NaraDisplayLang::Ko,
        );
        assert!(detail.is_none());
        assert_eq!(err.as_deref(), Some("저장된 초안 상세 정보가 없습니다."));

        let (detail_400, err_400) = super::resolve_draft_detail_outcome(
            Err((Some(400), "bad".to_string())),
            NaraDisplayLang::Ko,
        );
        assert!(detail_400.is_none());
        assert_eq!(
            err_400.as_deref(),
            Some("올바르지 않은 장애 초안 식별자입니다.")
        );

        let (detail_ok, err_ok) = super::resolve_draft_detail_outcome(
            Ok(serde_json::json!({ "draft_id": "d1" })),
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            detail_ok
                .as_ref()
                .and_then(|v| v.get("draft_id"))
                .and_then(serde_json::Value::as_str),
            Some("d1")
        );
        assert!(err_ok.is_none());
    }

    #[test]
    fn spot_check_problem_note_distinguishes_blank_bom_from_length_limit() {
        for blank in ["", "  \t\n ", "\u{FEFF}", "\u{FEFF}\u{200B} "] {
            assert_eq!(
                super::validate_spot_check_problem_note(blank, NaraDisplayLang::Ko).unwrap_err(),
                "발견한 문제를 입력해 주세요."
            );
        }
        let too_long = "a".repeat(super::SPOT_CHECK_NOTE_MAX + 1);
        assert_eq!(
            super::validate_spot_check_problem_note(&too_long, NaraDisplayLang::Ko).unwrap_err(),
            format!(
                "문제 설명은 {}자 이하로 입력해 주세요.",
                super::SPOT_CHECK_NOTE_MAX
            )
        );
        assert_eq!(
            super::validate_spot_check_problem_note(
                "\u{FEFF} retry fails \u{FEFF}",
                NaraDisplayLang::Ko
            )
            .unwrap(),
            "retry fails"
        );
    }

    #[test]
    fn incident_publish_requires_both_capability_and_store_flag() {
        use std::collections::BTreeMap;

        use desk_protocol::{
            CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
            CapabilityUnavailableReason, IncidentsStoreResponse,
        };

        let caps_with = |schema: u32, state: CapabilityState| Capabilities {
            schema,
            items: BTreeMap::from([(CapabilityId::AfIncidentPublish.id().to_string(), state)]),
            ..Default::default()
        };
        let store_with = |publish_supported: bool| IncidentsStoreResponse {
            publish_supported,
            ..IncidentsStoreResponse::default()
        };
        let available = caps_with(CAPABILITIES_SCHEMA, CapabilityState::Available);
        let disabled = caps_with(
            CAPABILITIES_SCHEMA,
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        );
        let missing = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::new(),
            ..Default::default()
        };
        let unknown_schema = caps_with(CAPABILITIES_SCHEMA + 1, CapabilityState::Available);
        let supported_store = store_with(true);
        let unsupported_store = store_with(false);

        assert!(super::is_incident_publish_supported(
            Some(&available),
            Some(&supported_store)
        ));
        assert!(!super::is_incident_publish_supported(
            None,
            Some(&supported_store)
        ));
        assert!(!super::is_incident_publish_supported(
            Some(&disabled),
            Some(&supported_store)
        ));
        assert!(!super::is_incident_publish_supported(
            Some(&missing),
            Some(&supported_store)
        ));
        assert!(!super::is_incident_publish_supported(
            Some(&unknown_schema),
            Some(&supported_store)
        ));
        assert!(!super::is_incident_publish_supported(
            Some(&available),
            None
        ));
        assert!(!super::is_incident_publish_supported(
            Some(&available),
            Some(&unsupported_store)
        ));
    }

    #[test]
    fn incident_publish_action_gate_only_blocks_approve_and_publish() {
        for action in ["approve", " publish ", "publish"] {
            assert!(super::is_incident_publish_action(action), "{action}");
        }
        for action in [
            "report",
            "forward-diagnostic",
            "reassign",
            "merge",
            "split",
            "link",
            "tracking",
            "evaluate-reopen",
        ] {
            assert!(!super::is_incident_publish_action(action), "{action}");
        }
        let banner = super::format_factory_error(
            super::INCIDENT_PUBLISH_UNSUPPORTED_NOTICE,
            NaraDisplayLang::Ko,
        );
        assert_eq!(banner.message, super::INCIDENT_PUBLISH_UNSUPPORTED_NOTICE);
    }

    #[test]
    fn incident_connection_reset_clears_publish_store_and_releases_busy_guard() {
        use std::collections::BTreeMap;

        use desk_protocol::{
            CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
            IncidentsStoreResponse,
        };

        let available = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::AfIncidentPublish.id().to_string(),
                CapabilityState::Available,
            )]),
            ..Default::default()
        };
        let mut store = Some(IncidentsStoreResponse {
            publish_supported: true,
            ..IncidentsStoreResponse::default()
        });
        let mut selected_incident_id = Some("inc-old".to_string());
        let mut busy = true;
        let mut action_gen = 7u64;
        let asked_before_reset = action_gen;

        assert!(super::is_incident_publish_supported(
            Some(&available),
            store.as_ref()
        ));

        super::apply_incident_connection_reset(
            &mut store,
            &mut selected_incident_id,
            &mut busy,
            &mut action_gen,
        );

        assert!(store.is_none());
        assert!(selected_incident_id.is_none());
        assert!(!busy);
        assert_eq!(action_gen, asked_before_reset + 1);
        assert!(!super::should_apply_incident_action_response(
            action_gen,
            asked_before_reset
        ));
        assert!(super::should_apply_incident_action_response(
            action_gen, action_gen
        ));
        assert!(!super::is_incident_publish_supported(
            Some(&available),
            store.as_ref()
        ));
        assert!(!super::is_incident_publish_supported(None, store.as_ref()));
    }

    #[test]
    fn post_merge_url_timestamp_and_migration_guards() {
        assert!(super::post_merge_safe_url("https://github.com/org/repo/pull/12").is_some());
        for bad in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://user:pass@github.com/org/repo/pull/12",
            "http://127.0.0.1:8080/pull/12",
            "http://10.0.0.5/pull/12",
            "http://192.168.1.10/pull/12",
            "http://localhost/pull/12",
            " https://github.com/org/repo/pull/12",
            "https://github.com/org/repo/pull/12 ",
            "\nhttps://github.com/org/repo/pull/12",
            "https://github.com/org/repo/pull/12\n",
            "\thttps://github.com/org/repo/pull/12",
            "https://github.com/org/repo/pull/12\t",
            "https://github.com/org/repo/pull/12\x00",
        ] {
            assert!(
                super::post_merge_safe_url(bad).is_none(),
                "expected reject: {bad:?}"
            );
        }

        let unknown_pause =
            super::factory_paused_reason("future_unknown_reason", NaraDisplayLang::Ko);
        assert!(!unknown_pause.contains("future_unknown_reason"));
        assert!(
            !super::factory_paused_reason("regression", NaraDisplayLang::Ko).contains("Paused:")
        );

        assert_ne!(
            super::post_merge_migration_paths_label(None, NaraDisplayLang::Ko),
            super::post_merge_migration_paths_label(Some(&[]), NaraDisplayLang::Ko)
        );
        let configured = super::post_merge_migration_paths_label(
            Some(&["migrations/**".to_string(), "db/migrate/**".to_string()]),
            NaraDisplayLang::Ko,
        );
        assert!(configured.contains("migrations/**") && configured.contains("db/migrate/**"));

        assert_eq!(
            super::format_post_merge_timestamp_local(Some("not-a-timestamp")),
            None
        );
        assert_eq!(super::format_post_merge_timestamp_local(None), None);
        let formatted = super::format_post_merge_timestamp_local(Some("2026-12-27T00:00:00Z"))
            .expect("valid timestamp");
        assert_eq!(formatted.len(), 16);
        assert!(!formatted.contains('T'));
        assert!(!formatted.contains('Z'));
    }

    #[test]
    fn factory_limits_builders_omit_post_merge_watch_from_outgoing_payload() {
        let initial = serde_json::json!({
            "dailyBudgetUsd": 25.0,
            "postMergeWatch": {
                "enabled": true,
                "environments": ["production"],
                "healthUrl": "https://example.com/health",
                "migrationPaths": []
            }
        });
        let updated_budget =
            super::build_daily_budget_limits(Some(&initial), Some(40.0)).expect("budget");
        assert_eq!(updated_budget["dailyBudgetUsd"], 40.0);
        assert!(updated_budget.get("postMergeWatch").is_none());

        let updated_spec = super::build_autonomy_payload_with_spec_approval(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&initial),
            true,
        );
        assert_eq!(updated_spec["limits"]["specApproval"], true);
        assert!(updated_spec["limits"].get("postMergeWatch").is_none());

        let updated_mode = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::Assisted,
            Some(&initial),
        );
        assert_eq!(updated_mode["limits"]["dailyBudgetUsd"], 25.0);
        assert!(updated_mode["limits"].get("postMergeWatch").is_none());

        let watch_only = serde_json::json!({
            "postMergeWatch": { "enabled": true }
        });
        let mode_without_other_limits = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::Assisted,
            Some(&watch_only),
        );
        assert!(mode_without_other_limits.get("limits").is_none());

        let merged_local =
            super::merge_preserved_local_post_merge_watch(Some(&initial), updated_budget);
        assert_eq!(merged_local["postMergeWatch"], initial["postMergeWatch"]);
        assert_eq!(merged_local["dailyBudgetUsd"], 40.0);

        let with_spec_on = serde_json::json!({
            "dailyBudgetUsd": 25.0,
            "specApproval": true,
            "postMergeWatch": { "enabled": true }
        });
        let dark_payload = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::DarkFactory,
            Some(&with_spec_on),
        );
        assert_eq!(dark_payload["mode"], "dark_factory");
        assert_eq!(dark_payload["limits"]["specApproval"], false);
        assert_eq!(dark_payload["limits"]["dailyBudgetUsd"], 25.0);
        assert!(dark_payload["limits"].get("postMergeWatch").is_none());

        let dark_from_empty =
            super::build_autonomy_mode_payload(super::FactoryAutonomyMode::DarkFactory, None);
        assert_eq!(dark_from_empty["limits"]["specApproval"], false);
        assert!(dark_from_empty["limits"].get("postMergeWatch").is_none());

        let dark_from_watch_only = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::DarkFactory,
            Some(&watch_only),
        );
        assert_eq!(dark_from_watch_only["limits"]["specApproval"], false);
        assert!(
            dark_from_watch_only["limits"]
                .get("postMergeWatch")
                .is_none()
        );

        let dark_budget = super::build_autonomy_payload_with_budget(
            super::FactoryAutonomyMode::DarkFactory,
            Some(&with_spec_on),
            Some(50.0),
        )
        .expect("dark budget payload");
        assert_eq!(dark_budget["limits"]["specApproval"], false);
        assert_eq!(dark_budget["limits"]["dailyBudgetUsd"], 50.0);
        assert!(dark_budget["limits"].get("postMergeWatch").is_none());

        let supervised_from_dark = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&dark_payload["limits"]),
        );
        assert_eq!(supervised_from_dark["mode"], "software_factory");
        assert_eq!(supervised_from_dark["limits"]["specApproval"], false);
        assert!(
            supervised_from_dark["limits"]
                .get("postMergeWatch")
                .is_none()
        );

        let supervised_preserving_true = super::build_autonomy_mode_payload(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&with_spec_on),
        );
        assert_eq!(supervised_preserving_true["limits"]["specApproval"], true);
        assert!(
            supervised_preserving_true["limits"]
                .get("postMergeWatch")
                .is_none()
        );

        let dark_toggle_blocked = super::build_autonomy_payload_with_spec_approval(
            super::FactoryAutonomyMode::DarkFactory,
            Some(&with_spec_on),
            true,
        );
        assert_eq!(dark_toggle_blocked["limits"]["specApproval"], false);
        assert!(
            dark_toggle_blocked["limits"]
                .get("postMergeWatch")
                .is_none()
        );

        assert!(super::validate_spec_changes_feedback("", NaraDisplayLang::Ko).is_err());
        assert!(super::validate_spec_changes_feedback("   \n\t ", NaraDisplayLang::Ko).is_err());
        let too_long = "가".repeat(super::SPEC_CHANGES_FEEDBACK_MAX_CHARS + 1);
        assert!(super::validate_spec_changes_feedback(&too_long, NaraDisplayLang::Ko).is_err());
        let padded_over_limit = format!(" {}", "a".repeat(super::SPEC_CHANGES_FEEDBACK_MAX_CHARS));
        assert!(
            super::validate_spec_changes_feedback(&padded_over_limit, NaraDisplayLang::Ko).is_err()
        );
        assert_eq!(
            super::validate_spec_changes_feedback("  예외 처리 보완  ", NaraDisplayLang::Ko)
                .expect("valid feedback"),
            "예외 처리 보완"
        );
        assert_eq!(
            super::tab_for_field(super::FiField::SpecChangesFeedback),
            super::FactoryIncidentsTab::Factory
        );
    }

    #[test]
    fn factory_tuning_helpers_and_fix_attempts_badge_enforce_contract() {
        let existing = serde_json::json!({
            "dailyBudgetUsd": 20.0,
            "maxConcurrentBuilds": 2,
            "maxFixAttempts": 1,
            "specApproval": true,
            "autoMerge": false,
            "allowDeploy": true,
            "postMergeWatch": { "enabled": true }
        });

        assert_eq!(super::saved_max_concurrent_builds(Some(&existing)), 2);
        assert_eq!(super::saved_max_concurrent_builds(None), 1);
        assert_eq!(
            super::saved_max_concurrent_builds(Some(&serde_json::json!({
                "maxConcurrentBuilds": 0
            }))),
            1
        );
        assert_eq!(super::saved_max_fix_attempts(Some(&existing)), 1);
        assert_eq!(super::saved_max_fix_attempts(None), 2);
        assert_eq!(
            super::saved_max_fix_attempts(Some(&serde_json::json!({ "maxFixAttempts": 99 }))),
            2
        );

        let conc_payload = super::build_autonomy_payload_with_max_concurrent_builds(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&existing),
            4,
        )
        .expect("valid concurrent payload");
        assert_eq!(conc_payload["limits"]["maxConcurrentBuilds"], 4);
        assert_eq!(conc_payload["limits"]["maxFixAttempts"], 1);
        assert_eq!(conc_payload["limits"]["dailyBudgetUsd"], 20.0);
        assert_eq!(conc_payload["limits"]["specApproval"], true);
        assert!(conc_payload["limits"].get("autoMerge").is_none());
        assert!(conc_payload["limits"].get("allowDeploy").is_none());
        assert!(conc_payload["limits"].get("postMergeWatch").is_none());
        assert!(
            super::build_autonomy_payload_with_max_concurrent_builds(
                super::FactoryAutonomyMode::SoftwareFactory,
                Some(&existing),
                0,
            )
            .is_err()
        );

        let legacy_high_fix = serde_json::json!({
            "dailyBudgetUsd": 20.0,
            "specApproval": true,
            "maxConcurrentBuilds": 1,
            "maxFixAttempts": 9
        });
        let conc_clamped = super::build_autonomy_payload_with_max_concurrent_builds(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&legacy_high_fix),
            3,
        )
        .expect("clamps legacy maxFixAttempts=9");
        assert_eq!(conc_clamped["limits"]["maxConcurrentBuilds"], 3);
        assert_eq!(conc_clamped["limits"]["maxFixAttempts"], 2);
        assert_eq!(conc_clamped["limits"]["specApproval"], true);
        assert_eq!(conc_clamped["limits"]["dailyBudgetUsd"], 20.0);

        let legacy_zero_conc = serde_json::json!({
            "dailyBudgetUsd": 20.0,
            "specApproval": true,
            "maxConcurrentBuilds": 0,
            "maxFixAttempts": 1
        });
        let fix_normalized = super::build_autonomy_payload_with_max_fix_attempts(
            super::FactoryAutonomyMode::SoftwareFactory,
            Some(&legacy_zero_conc),
            2,
        )
        .expect("normalizes legacy maxConcurrentBuilds=0");
        assert_eq!(fix_normalized["limits"]["maxConcurrentBuilds"], 1);
        assert_eq!(fix_normalized["limits"]["maxFixAttempts"], 2);
        assert_eq!(fix_normalized["limits"]["specApproval"], true);
        assert_eq!(fix_normalized["limits"]["dailyBudgetUsd"], 20.0);

        let corrupted_limits = serde_json::json!({
            "dailyBudgetUsd": 20.0,
            "maxFixAttempts": "invalid"
        });
        assert!(
            super::build_autonomy_payload_with_max_concurrent_builds(
                super::FactoryAutonomyMode::SoftwareFactory,
                Some(&corrupted_limits),
                2,
            )
            .is_err()
        );

        let fix_payload = super::build_autonomy_payload_with_max_fix_attempts(
            super::FactoryAutonomyMode::DarkFactory,
            Some(&existing),
            0,
        )
        .expect("valid maxFixAttempts payload");
        assert_eq!(fix_payload["limits"]["maxFixAttempts"], 0);
        assert_eq!(fix_payload["limits"]["specApproval"], false);
        assert_eq!(fix_payload["limits"]["maxConcurrentBuilds"], 2);
        assert_eq!(fix_payload["limits"]["dailyBudgetUsd"], 20.0);
        assert!(fix_payload["limits"].get("autoMerge").is_none());
        assert!(fix_payload["limits"].get("postMergeWatch").is_none());
        assert!(
            super::build_autonomy_payload_with_max_fix_attempts(
                super::FactoryAutonomyMode::SoftwareFactory,
                Some(&existing),
                3,
            )
            .is_err()
        );

        let learn_payload = super::build_autonomy_payload_with_learn_from_reviews(
            super::FactoryAutonomyMode::SoftwareFactory,
            false,
        )
        .expect("learnFromReviews patch");
        assert_eq!(learn_payload["mode"], "software_factory");
        assert_eq!(learn_payload["tuning"]["learnFromReviews"], false);
        assert!(learn_payload.get("limits").is_none());

        assert!(super::saved_learn_from_reviews(None));
        let loop_off = super::FactoryLoopRecord {
            project_id: "p1".to_string(),
            state: "idle".to_string(),
            loop_data: serde_json::json!({ "tuning": { "learnFromReviews": false } }),
            updated_at: String::new(),
        };
        assert!(!super::saved_learn_from_reviews(Some(&loop_off)));

        let mut empty_state = super::FactoryProjectState {
            project_id: "p1".to_string(),
            ..Default::default()
        };
        super::apply_saved_tuning_to_factory_state(&mut empty_state, loop_off.clone(), false);
        assert_eq!(empty_state.loop_state, Some(loop_off));

        assert!(super::can_edit_factory_tuning_flags(
            false, false, true, true, true, true
        ));
        assert!(!super::can_edit_factory_tuning_flags(
            true, false, true, true, true, true
        ));
        assert!(!super::can_edit_factory_tuning_flags(
            false, true, true, true, true, true
        ));
        assert!(!super::can_edit_factory_tuning_flags(
            false, false, false, true, true, true
        ));
        assert!(!super::can_edit_factory_tuning_flags(
            false, false, true, false, true, true
        ));
        assert!(!super::can_edit_factory_tuning_flags(
            false, false, true, true, false, true
        ));
        assert!(!super::can_edit_factory_tuning_flags(
            false, false, true, true, true, false
        ));

        let zero_fix = super::FactoryItemRecord {
            id: "i-0".to_string(),
            stage: "building".to_string(),
            work_key: "issue:1".to_string(),
            item: serde_json::json!({ "retry_count": 3, "fixAttempts": 0, "maxFixAttempts": 2 }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_fix_attempts_badge(&zero_fix, NaraDisplayLang::Ko),
            None
        );

        let mid_fix = super::FactoryItemRecord {
            id: "i-1".to_string(),
            stage: "building".to_string(),
            work_key: "issue:2".to_string(),
            item: serde_json::json!({ "retry_count": 4, "fixAttempts": 1, "maxFixAttempts": 2 }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_fix_attempts_badge(&mid_fix, NaraDisplayLang::Ko),
            Some(("수정 1/2회".to_string(), super::StatusTone::Running))
        );

        let last_building = super::FactoryItemRecord {
            id: "i-2b".to_string(),
            stage: "building".to_string(),
            work_key: "issue:2b".to_string(),
            item: serde_json::json!({ "fixAttempts": 2, "maxFixAttempts": 2 }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_fix_attempts_badge(&last_building, NaraDisplayLang::Ko),
            Some(("수정 2/2회".to_string(), super::StatusTone::Running))
        );

        let merged_done = super::FactoryItemRecord {
            id: "i-2m".to_string(),
            stage: "merged".to_string(),
            work_key: "issue:2m".to_string(),
            item: serde_json::json!({ "fixAttempts": 2, "maxFixAttempts": 2 }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_fix_attempts_badge(&merged_done, NaraDisplayLang::Ko),
            Some(("수정 2/2회".to_string(), super::StatusTone::Idle))
        );

        let cap_fix = super::FactoryItemRecord {
            id: "i-2".to_string(),
            stage: "held".to_string(),
            work_key: "issue:3".to_string(),
            item: serde_json::json!({ "fix_attempts": 2, "maxFixAttempts": 2 }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_fix_attempts_badge(&cap_fix, NaraDisplayLang::Ko),
            Some(("수정 2/2회".to_string(), super::StatusTone::Needs))
        );

        let over_cap_held = super::FactoryItemRecord {
            id: "i-3".to_string(),
            stage: "held".to_string(),
            work_key: "issue:4".to_string(),
            item: serde_json::json!({ "fixAttempts": 2, "maxFixAttempts": 1 }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(
            super::factory_fix_attempts_badge(&over_cap_held, NaraDisplayLang::Ko),
            Some(("수정 2회 (상한 1회)".to_string(), super::StatusTone::Needs))
        );
    }
}
