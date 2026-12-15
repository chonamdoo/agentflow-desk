use crate::theme::dim;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    BotHealthEntryDto, BotHealthStatusDto, BotSkillHealthSummaryDto, CAPABILITIES_SCHEMA,
    Capabilities, CapabilityId, CapabilityState, CreateOncallReproPlanRequest, DeskClient,
    HEALTH_STUDIO_DEFAULT_WINDOW_DAYS, HEALTH_STUDIO_MAX_HILL_ROUNDS, HealthStudioSnapshot,
    HillClimbRunSummaryDto, IncidentSeverityDto, OncallReproPlanDto, OncallReproRunsResponseDto,
    ReproApprovalStatusDto, ReproSurfaceDto, SkillHealthEntryDto, StartHillClimbRequest,
    StartHillClimbResponse, is_oncall_repro_disabled,
};
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, ScrollHandle, SharedString, Stateful, Styled, Subscription, Window,
    div, prelude::*, px, rgb, rgba,
};
use tokio::runtime::Runtime;

use crate::features::qa::browser_field::{BrowserField, FieldSubmitted};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, card_surface, card_surface_flat,
    danger_pill_colors, genui, neutral_chip, primary_action_style, radius, space, status_pill,
    type_scale, well_surface,
};
use crate::ui_components::{ChildLayoutProbe, probe_div_children, render_block_scroll_viewport};

pub const HEALTH_WINDOW_OPTIONS: [u32; 4] = [7, 14, 30, 90];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HealthStudioTab {
    #[default]
    BotHealth,
    OncallRepro,
    HillClimb,
}

impl HealthStudioTab {
    pub const ALL: [Self; 3] = [Self::BotHealth, Self::OncallRepro, Self::HillClimb];

    pub fn id(self) -> &'static str {
        match self {
            Self::BotHealth => "health-studio-tab-bot-health",
            Self::OncallRepro => "health-studio-tab-oncall-repro",
            Self::HillClimb => "health-studio-tab-hill-climb",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::BotHealth => "봇·스킬 상태",
            Self::OncallRepro => "문제 재현",
            Self::HillClimb => "스킬 자동 개선",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BotHealthFilter {
    #[default]
    All,
    Healthy,
    Degraded,
    Failing,
    Idle,
}

impl BotHealthFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Healthy,
        Self::Degraded,
        Self::Failing,
        Self::Idle,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::All => "health-studio-filter-all",
            Self::Healthy => "health-studio-filter-healthy",
            Self::Degraded => "health-studio-filter-degraded",
            Self::Failing => "health-studio-filter-failing",
            Self::Idle => "health-studio-filter-idle",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::All => "전체",
            Self::Healthy => "정상",
            Self::Degraded => "주의",
            Self::Failing => "실패",
            Self::Idle => "쉬는 중",
        }
    }

    pub fn matches(self, status: BotHealthStatusDto) -> bool {
        match self {
            Self::All => true,
            Self::Healthy => status == BotHealthStatusDto::Healthy,
            Self::Degraded => status == BotHealthStatusDto::Degraded,
            Self::Failing => status == BotHealthStatusDto::Failing,
            Self::Idle => status == BotHealthStatusDto::Idle,
        }
    }
}

pub struct HealthStudioCallbacks {
    pub on_refresh: Arc<dyn Fn(u32, u64) + Send + Sync>,
    pub on_create_repro_plan: Arc<dyn Fn(CreateOncallReproPlanRequest) + Send + Sync>,
    pub on_decide_repro_plan: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_start_hill_climb: Arc<dyn Fn(StartHillClimbRequest) + Send + Sync>,
}

pub struct HealthStudioPane {
    pub focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    active_tab: HealthStudioTab,
    window_days: u32,
    bot_filter: BotHealthFilter,
    repro_surface: ReproSurfaceDto,
    selected_plan_id: Option<String>,
    repro_diagnostics_expanded: bool,
    hill_climb_diagnostics_expanded: bool,
    hill_skill_id: Entity<BrowserField>,
    hill_skill_path: Entity<BrowserField>,
    hill_benchmark_path: Entity<BrowserField>,
    hill_seal_path: Entity<BrowserField>,
    hill_traces_path: Entity<BrowserField>,
    hill_candidates: Entity<BrowserField>,
    hill_max_rounds: u32,
    hill_advanced_expanded: bool,
    starting_hill_climb: bool,
    hill_climb_form_error: Option<String>,
    last_started_hill_climb: Option<StartHillClimbResponse>,
    _field_subs: Vec<Subscription>,
    latest_request_gen: u64,
    loading: bool,
    submitting_plan: bool,
    deciding_plan_id: Option<String>,
    action_notice: Option<String>,
    snapshot: HealthStudioSnapshot,
    scroll_handle: ScrollHandle,
    pub(crate) capabilities: Option<Capabilities>,
    client_slot: Option<Arc<Mutex<Option<DeskClient>>>>,
    runtime: Option<Arc<Runtime>>,
    repro_loaded_for_gen: Option<u64>,
    callbacks: HealthStudioCallbacks,
    pub(crate) layout_probe: Option<ChildLayoutProbe>,
}

pub fn format_percent(ratio: Option<f64>) -> String {
    match ratio {
        Some(v) if v.is_finite() => format!("{:.1}%", (v.clamp(0.0, 1.0) * 100.0)),
        _ => "—".to_string(),
    }
}

pub fn format_usd(amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return "$0.00".to_string();
    }
    if amount < 0.01 {
        return format!("${amount:.4}");
    }
    format!("${amount:.2}")
}

pub fn format_lift_points(delta: f64) -> String {
    if !delta.is_finite() {
        return "0.0%p".to_string();
    }
    let pts = (delta * 1000.0).round() / 10.0;
    if pts > 0.0 {
        format!("+{pts:.1}%p")
    } else {
        format!("{pts:.1}%p")
    }
}

pub fn bot_health_badge(status: BotHealthStatusDto) -> (&'static str, &'static str, StatusTone) {
    match status {
        BotHealthStatusDto::Healthy => ("●", "정상", StatusTone::Done),
        BotHealthStatusDto::Degraded => ("▲", "주의", StatusTone::Needs),
        BotHealthStatusDto::Failing => ("✕", "실패", StatusTone::Failed),
        BotHealthStatusDto::Idle => ("○", "쉬는 중", StatusTone::Idle),
    }
}

pub fn skill_sample_count(skill: &SkillHealthEntryDto) -> u64 {
    skill.sample_count.unwrap_or(0)
}

pub fn skill_health_badge(skill: &SkillHealthEntryDto) -> (&'static str, &'static str, StatusTone) {
    if skill.failing_bots > 0 {
        ("✕", "실패 감지", StatusTone::Failed)
    } else if !skill.bundled_present {
        ("▲", "확인 필요", StatusTone::Needs)
    } else if skill_sample_count(skill) == 0 {
        ("○", "미계측", StatusTone::Idle)
    } else if skill.healthy_bots == 0 {
        ("▲", "확인 필요", StatusTone::Needs)
    } else {
        ("●", "안정", StatusTone::Done)
    }
}

pub fn format_skill_metrics(skill: &SkillHealthEntryDto) -> String {
    match skill.sample_count {
        Some(count) if count > 0 => format!(
            "연결 봇 {}개 · 활성 {}개 · 정상 {}개 · 실패 {}개 · 실행 표본 {}회",
            skill.pinned_bot_count,
            skill.active_bots.len(),
            skill.healthy_bots,
            skill.failing_bots,
            count
        ),
        _ => format!(
            "연결 봇 {}개 · 활성 {}개 · 정상 {}개 · 실패 {}개 · 실행 표본 미계측",
            skill.pinned_bot_count,
            skill.active_bots.len(),
            skill.healthy_bots,
            skill.failing_bots
        ),
    }
}

pub fn approval_status_badge(
    status: ReproApprovalStatusDto,
) -> (&'static str, &'static str, StatusTone) {
    match status {
        ReproApprovalStatusDto::AwaitingOwnerApproval => ("▲", "사람 승인 대기", StatusTone::Needs),
        ReproApprovalStatusDto::ApprovedForSandbox => ("●", "계획 승인됨", StatusTone::Done),
        ReproApprovalStatusDto::Rejected => ("✕", "거절됨", StatusTone::Refusal),
    }
}

pub fn severity_badge(severity: IncidentSeverityDto) -> (&'static str, &'static str, StatusTone) {
    match severity {
        IncidentSeverityDto::Critical => ("!", "심각도 치명", StatusTone::Failed),
        IncidentSeverityDto::High => ("▲", "심각도 높음", StatusTone::Needs),
        IncidentSeverityDto::Medium => ("●", "심각도 보통", StatusTone::Running),
        IncidentSeverityDto::Low => ("○", "심각도 낮음", StatusTone::Idle),
    }
}

pub fn hill_climb_verdict_badge(verdict: &str) -> (&'static str, &'static str, StatusTone) {
    match desk_protocol::health_studio::normalize_hill_climb_verdict(verdict).as_str() {
        "PASS" => ("●", "개선 통과", StatusTone::Done),
        "IMPROVED" => ("●", "점수 개선됨", StatusTone::Done),
        "DISCARDED" => ("○", "개선 보류", StatusTone::Idle),
        "ESCALATE_STEP_BACK" => ("▲", "상한 도달 · 재검토", StatusTone::Needs),
        "BLOCKED_ARCH_GAP" => ("✕", "구조 개선 필요", StatusTone::Failed),
        "BENCHMARK_TAMPERED" => ("✕", "봉인 검증 실패", StatusTone::Failed),
        "BUDGET_EXCEEDED" => ("○", "예산 상한 도달", StatusTone::Refusal),
        _ => ("○", "확인 필요", StatusTone::Idle),
    }
}

pub fn surface_id(surface: ReproSurfaceDto) -> &'static str {
    match surface {
        ReproSurfaceDto::Web => "web",
        ReproSurfaceDto::Gpui => "gpui",
        ReproSurfaceDto::Api => "api",
        ReproSurfaceDto::Ios => "ios",
        ReproSurfaceDto::Android => "android",
    }
}

pub fn surface_label_ko(surface: ReproSurfaceDto) -> &'static str {
    match surface {
        ReproSurfaceDto::Web => "웹",
        ReproSurfaceDto::Gpui => "데스크톱",
        ReproSurfaceDto::Api => "서버 API",
        ReproSurfaceDto::Ios => "iOS",
        ReproSurfaceDto::Android => "Android",
    }
}

pub fn translate_error_ko(raw: &str) -> String {
    const CODE_MESSAGES: &[(&str, &str)] = &[
        (
            "capability_unavailable",
            "현재 확장 기능이 비활성화되어 문제 재현 기능을 사용할 수 없습니다.",
        ),
        (
            "host_boot_hold",
            "호스트가 대기 잠금 상태입니다. 잠금을 해제한 뒤 다시 시도해 주세요.",
        ),
        (
            "owner_approval_required",
            "데스크톱 소유자 세션에서만 재현 계획을 승인하거나 거절할 수 있습니다.",
        ),
        (
            "already_decided",
            "이미 승인 또는 거절 처리가 끝난 계획입니다.",
        ),
        (
            "repro_queue_full",
            "승인 대기 중인 계획이 최대치에 도달했습니다. 기존 계획을 먼저 처리해 주세요.",
        ),
        (
            "invalid_git_ref",
            "Git 참조 형식이 올바르지 않습니다. 브랜치명·태그명·커밋 해시를 확인해 주세요.",
        ),
        (
            "invalid_target_url",
            "대상 URL은 안전한 http/https 주소(로컬·공개 호스트)만 허용됩니다.",
        ),
        (
            "missing_title_or_summary",
            "장애 제목과 요약 내용을 모두 입력해 주세요.",
        ),
        ("invalid_decision", "허용되지 않은 승인 결정 요청입니다."),
        (
            "invalid_json",
            "요청 본문 형식을 해석하지 못했습니다. 입력값을 확인해 주세요.",
        ),
        ("invalid_query", "조회 조건이 올바르지 않습니다."),
        ("plan_not_found", "해당 재현 계획을 찾을 수 없습니다."),
        (
            "payload_too_large",
            "입력 크기가 허용 한도를 초과했습니다. 로그를 줄여 다시 시도해 주세요.",
        ),
        (
            "secret_redaction_failed",
            "민감 정보 보호 검사에 걸려 응답을 차단했습니다. 입력과 리포트를 확인해 주세요.",
        ),
        (
            "skill_eval_runner_unavailable",
            "오프라인 스킬 평가 실행 파일을 찾지 못했습니다. 서버 설치 구성을 확인해 주세요.",
        ),
        (
            "missing_hill_climb_inputs",
            "스킬 파일과 봉인된 기준 파일 경로를 모두 지정해야 시험을 실행할 수 있습니다.",
        ),
        (
            "offline_layer_zero_required",
            "스킬 자동 개선은 유료 호출이 없는 오프라인 기본 모드로만 실행할 수 있습니다.",
        ),
        (
            "invalid_max_rounds",
            "반복 횟수는 1회에서 3회 사이로만 지정할 수 있습니다.",
        ),
        (
            "hill_climb_read_failed",
            "스킬 개선 시험 기록을 읽지 못했습니다. 데이터 폴더 상태를 확인해 주세요.",
        ),
        (
            "hill_climb_exec_failed",
            "스킬 개선 시험 실행 중 오류가 발생했습니다. 입력 파일을 확인한 뒤 다시 시도해 주세요.",
        ),
        (
            "path_escape",
            "허용된 작업 폴더 바깥 경로에는 접근할 수 없습니다.",
        ),
        ("invalid_plan_id", "재현 계획 ID 형식이 올바르지 않습니다."),
        (
            "invalid_window_days",
            "집계 기간은 1일에서 90일 사이로 선택해 주세요.",
        ),
        ("invalid_limit", "조회 개수 설정이 올바르지 않습니다."),
        (
            "invalid_request",
            "요청 입력값이 올바르지 않습니다. 입력 내용을 확인한 뒤 다시 시도해 주세요.",
        ),
        ("method_not_allowed", "지원하지 않는 요청 방식입니다."),
        (
            "invalid_candidates",
            "후보 스킬 경로는 최대 3개까지 비어 있지 않은 문자열로 입력해 주세요.",
        ),
        (
            "invalid_skill_id",
            "스킬 ID에 사용할 수 없는 문자가 들어 있습니다.",
        ),
        (
            "invalid_skill_path",
            "스킬 파일 경로 형식이 올바르지 않습니다.",
        ),
        (
            "invalid_seal_path",
            "기준 봉인 파일 경로 형식이 올바르지 않습니다.",
        ),
        (
            "invalid_traces_path",
            "실행 추적 파일 경로 형식이 올바르지 않습니다.",
        ),
        (
            "symlink_rejected",
            "보안을 위해 심볼릭 링크 경로는 허용되지 않습니다.",
        ),
        (
            "task_join_failed",
            "요청 처리 중 내부 작업이 중단되었습니다. 잠시 후 다시 시도해 주세요.",
        ),
    ];
    for (code, message) in CODE_MESSAGES {
        if raw.contains(code) {
            return (*message).to_string();
        }
    }
    if raw.contains("http error 401") {
        return "인증 세션이 유효하지 않습니다. 다시 로그인하거나 데스크톱 세션을 확인해 주세요."
            .to_string();
    }
    if raw.contains("http error 403") {
        return "현재 세션 권한으로는 이 작업을 수행할 수 없습니다.".to_string();
    }
    if raw.contains("http error 404") {
        return "요청한 항목을 찾을 수 없습니다.".to_string();
    }
    "서버와 통신하지 못했습니다. 새로고침해 다시 시도해 주세요.".to_string()
}

pub fn total_estimated_cost_usd(summary: &BotSkillHealthSummaryDto) -> f64 {
    summary
        .bots
        .iter()
        .map(|b| {
            if b.estimated_cost_usd.is_finite() {
                b.estimated_cost_usd
            } else {
                0.0
            }
        })
        .sum()
}

pub fn filter_bots(bots: &[BotHealthEntryDto], filter: BotHealthFilter) -> Vec<&BotHealthEntryDto> {
    bots.iter()
        .filter(|bot| filter.matches(bot.health_status))
        .collect()
}

struct HillClimbInputs<'a> {
    skill_id: &'a str,
    skill_path: &'a str,
    benchmark_path: &'a str,
    seal_path: &'a str,
    traces_path: &'a str,
    candidates: &'a str,
}

fn build_hill_climb_request(
    inputs: HillClimbInputs<'_>,
    max_rounds: u32,
    hard_cap: u32,
) -> Result<StartHillClimbRequest, &'static str> {
    let cap = hard_cap.clamp(1, HEALTH_STUDIO_MAX_HILL_ROUNDS);
    let skill_id = inputs.skill_id.trim();
    let skill_path = inputs.skill_path.trim();
    let benchmark_path = inputs.benchmark_path.trim();
    let seal_path = inputs.seal_path.trim();
    let traces_path = inputs.traces_path.trim();
    let candidate_paths: Vec<String> = inputs
        .candidates
        .split(['\n', '\r', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    if skill_id.is_empty() && skill_path.is_empty() {
        return Err("스킬 ID 또는 스킬 파일 경로 중 하나를 입력해 주세요.");
    }
    if !skill_path.is_empty() && skill_id.is_empty() && benchmark_path.is_empty() {
        return Err("스킬 파일 경로를 직접 지정할 때는 기준 시험 파일 경로도 입력해 주세요.");
    }
    if candidate_paths.len() > cap as usize {
        return Err("후보 스킬 파일 경로는 최대 허용 라운드 수 이하로 입력해 주세요.");
    }

    Ok(StartHillClimbRequest {
        skill_id: (!skill_id.is_empty()).then(|| skill_id.to_string()),
        skill_path: (!skill_path.is_empty()).then(|| skill_path.to_string()),
        benchmark_path: (!benchmark_path.is_empty()).then(|| benchmark_path.to_string()),
        seal_path: (!seal_path.is_empty()).then(|| seal_path.to_string()),
        traces_path: (!traces_path.is_empty()).then(|| traces_path.to_string()),
        candidate_paths,
        max_rounds: Some(max_rounds.clamp(1, cap)),
    })
}

impl HealthStudioPane {
    pub fn new(
        theme_mode: ThemeMode,
        callbacks: HealthStudioCallbacks,
        cx: &mut Context<Self>,
    ) -> Self {
        let make_field = |placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut f = BrowserField::new(placeholder, cx);
                f.set_theme(theme_mode, cx);
                f
            })
        };
        let hill_skill_id = make_field("예: ops-audit 또는 control-desk", cx);
        let hill_skill_path = make_field("skill-eval-loop/inputs/base/SKILL.md", cx);
        let hill_benchmark_path = make_field("skill-eval-loop/inputs/bench.json", cx);
        let hill_seal_path = make_field("skill-eval-loop/inputs/bench.seal.json", cx);
        let hill_traces_path = make_field("skill-eval-loop/inputs/traces.json", cx);
        let hill_candidates = make_field("쉼표로 구분 (최대 3개)", cx);
        let _field_subs = [
            &hill_skill_id,
            &hill_skill_path,
            &hill_benchmark_path,
            &hill_seal_path,
            &hill_traces_path,
            &hill_candidates,
        ]
        .into_iter()
        .map(|field| {
            cx.subscribe(field, |this, _, _: &FieldSubmitted, cx| {
                this.submit_hill_climb(cx);
            })
        })
        .collect();
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode,
            active_tab: HealthStudioTab::BotHealth,
            window_days: HEALTH_STUDIO_DEFAULT_WINDOW_DAYS,
            bot_filter: BotHealthFilter::All,
            repro_surface: ReproSurfaceDto::Gpui,
            selected_plan_id: None,
            repro_diagnostics_expanded: false,
            hill_climb_diagnostics_expanded: false,
            hill_skill_id,
            hill_skill_path,
            hill_benchmark_path,
            hill_seal_path,
            hill_traces_path,
            hill_candidates,
            hill_max_rounds: HEALTH_STUDIO_MAX_HILL_ROUNDS,
            hill_advanced_expanded: false,
            starting_hill_climb: false,
            hill_climb_form_error: None,
            last_started_hill_climb: None,
            _field_subs,
            latest_request_gen: 0,
            loading: false,
            submitting_plan: false,
            deciding_plan_id: None,
            action_notice: None,
            snapshot: HealthStudioSnapshot::default(),
            scroll_handle: ScrollHandle::new(),
            capabilities: None,
            client_slot: None,
            runtime: None,
            repro_loaded_for_gen: None,
            callbacks,
            layout_probe: None,
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.capabilities != capabilities {
            self.capabilities = capabilities;
            self.repro_loaded_for_gen = None;
            cx.notify();
        }
    }

    pub fn set_backend_context(
        &mut self,
        client_slot: Arc<Mutex<Option<DeskClient>>>,
        runtime: Arc<Runtime>,
    ) {
        self.client_slot = Some(client_slot);
        self.runtime = Some(runtime);
    }

    fn backend_client_and_runtime(&self) -> Option<(DeskClient, Arc<Runtime>)> {
        let slot = self.client_slot.as_ref()?;
        let runtime = self.runtime.clone()?;
        let client = slot.lock().ok().and_then(|g| g.clone())?;
        Some((client, runtime))
    }

    fn spawn_repro_task<T, F, A>(&self, cx: &mut Context<Self>, work: F, apply: A)
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, String>> + Send + 'static,
        A: FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let (tx, rx) = async_channel::bounded::<Result<T, String>>(1);
        runtime.spawn(async move {
            let outcome = work.await;
            let _ = tx.send(outcome).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.recv().await {
                let _ = this.update(cx, |view, cx| {
                    apply(view, result, cx);
                });
            }
        })
        .detach();
    }

    fn is_capability_available(&self, id: CapabilityId) -> bool {
        let Some(caps) = self.capabilities.as_ref() else {
            return false;
        };
        if caps.schema != CAPABILITIES_SCHEMA {
            return false;
        }
        matches!(caps.items.get(id.id()), Some(CapabilityState::Available))
    }

    pub fn set_tab(&mut self, tab: HealthStudioTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            cx.notify();
        }
    }

    fn probe_children(&self, tag: &'static str, el: Div) -> Div {
        probe_div_children(self.layout_probe.as_ref(), tag, el)
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        for field in [
            &self.hill_skill_id,
            &self.hill_skill_path,
            &self.hill_benchmark_path,
            &self.hill_seal_path,
            &self.hill_traces_path,
            &self.hill_candidates,
        ] {
            field.update(cx, |f, cx| f.set_theme(mode, cx));
        }
        cx.notify();
    }

    pub fn window_days(&self) -> u32 {
        self.window_days
    }

    pub fn begin_loading(&mut self, cx: &mut Context<Self>) -> u64 {
        self.latest_request_gen = self.latest_request_gen.wrapping_add(1);
        self.loading = true;
        cx.notify();
        self.latest_request_gen
    }

    pub fn apply_snapshot(
        &mut self,
        request_gen: u64,
        snapshot: HealthStudioSnapshot,
        cx: &mut Context<Self>,
    ) {
        if request_gen != self.latest_request_gen {
            return;
        }
        self.loading = false;
        let prev_repro_runs = self.snapshot.repro_runs.clone();
        let prev_repro_error = self.snapshot.repro_error.clone();
        self.snapshot = snapshot;
        if self.snapshot.repro_runs.is_none() && self.snapshot.repro_error.is_none() {
            self.snapshot.repro_runs = prev_repro_runs;
            self.snapshot.repro_error = prev_repro_error;
        }
        if let Some(repro) = &self.snapshot.repro_runs {
            let keep_selected = self
                .selected_plan_id
                .as_deref()
                .is_some_and(|id| repro.runs.iter().any(|r| r.plan_id == id));
            if !keep_selected {
                self.selected_plan_id = repro.runs.first().map(|r| r.plan_id.clone());
            }
        }
        cx.notify();
    }

    pub fn apply_repro_runs(
        &mut self,
        request_gen: u64,
        result: Result<OncallReproRunsResponseDto, String>,
        cx: &mut Context<Self>,
    ) {
        if request_gen != self.latest_request_gen {
            return;
        }
        match result {
            Ok(runs) => {
                let keep_selected = self
                    .selected_plan_id
                    .as_deref()
                    .is_some_and(|id| runs.runs.iter().any(|r| r.plan_id == id));
                if !keep_selected {
                    self.selected_plan_id = runs.runs.first().map(|r| r.plan_id.clone());
                }
                self.snapshot.repro_runs = Some(runs);
                self.snapshot.repro_error = None;
            }
            Err(err) => {
                self.snapshot.repro_runs = None;
                self.snapshot.repro_error = Some(err);
            }
        }
        cx.notify();
    }

    pub fn apply_plan_created(
        &mut self,
        result: Result<OncallReproPlanDto, String>,
        cx: &mut Context<Self>,
    ) {
        self.submitting_plan = false;
        match result {
            Ok(plan) => {
                self.selected_plan_id = Some(plan.plan_id);
                self.action_notice = Some(
                    "읽기 전용 재현 계획이 생성되었습니다. 소유자 승인 대기 중입니다.".to_string(),
                );
                let req_gen = self.begin_loading(cx);
                let on_refresh = self.callbacks.on_refresh.clone();
                on_refresh(self.window_days, req_gen);
            }
            Err(err) => {
                self.action_notice = Some(translate_error_ko(&err));
            }
        }
        cx.notify();
    }

    pub fn apply_plan_decided(
        &mut self,
        result: Result<OncallReproPlanDto, String>,
        cx: &mut Context<Self>,
    ) {
        self.deciding_plan_id = None;
        match result {
            Ok(plan) => {
                self.selected_plan_id = Some(plan.plan_id);
                let msg = match plan.approval_status {
                    ReproApprovalStatusDto::ApprovedForSandbox => {
                        "계획 승인 기록이 저장되었습니다. 자동 실행되지는 않습니다."
                    }
                    ReproApprovalStatusDto::Rejected => "계획 거절 기록이 저장되었습니다.",
                    ReproApprovalStatusDto::AwaitingOwnerApproval => "상태가 갱신되었습니다.",
                };
                self.action_notice = Some(msg.to_string());
                let req_gen = self.begin_loading(cx);
                let on_refresh = self.callbacks.on_refresh.clone();
                on_refresh(self.window_days, req_gen);
            }
            Err(err) => {
                self.action_notice = Some(translate_error_ko(&err));
            }
        }
        cx.notify();
    }

    fn effective_hill_cap(&self) -> u32 {
        self.snapshot
            .hill_climb_runs
            .as_ref()
            .map(|h| h.hard_max_rounds_cap)
            .unwrap_or(HEALTH_STUDIO_MAX_HILL_ROUNDS)
            .clamp(1, HEALTH_STUDIO_MAX_HILL_ROUNDS)
    }

    pub fn submit_hill_climb(&mut self, cx: &mut Context<Self>) {
        if self.starting_hill_climb {
            return;
        }
        let cap = self.effective_hill_cap();
        let req = match build_hill_climb_request(
            HillClimbInputs {
                skill_id: self.hill_skill_id.read(cx).text(),
                skill_path: self.hill_skill_path.read(cx).text(),
                benchmark_path: self.hill_benchmark_path.read(cx).text(),
                seal_path: self.hill_seal_path.read(cx).text(),
                traces_path: self.hill_traces_path.read(cx).text(),
                candidates: self.hill_candidates.read(cx).text(),
            },
            self.hill_max_rounds,
            cap,
        ) {
            Ok(req) => req,
            Err(msg) => {
                self.hill_climb_form_error = Some(msg.to_string());
                cx.notify();
                return;
            }
        };
        self.starting_hill_climb = true;
        self.hill_climb_form_error = None;
        let on_start = self.callbacks.on_start_hill_climb.clone();
        on_start(req);
        cx.notify();
    }

    pub fn apply_hill_climb_started(
        &mut self,
        result: Result<StartHillClimbResponse, String>,
        cx: &mut Context<Self>,
    ) {
        self.starting_hill_climb = false;
        match result {
            Ok(resp) => {
                self.last_started_hill_climb = Some(resp);
                self.hill_climb_form_error = None;
                let req_gen = self.begin_loading(cx);
                let on_refresh = self.callbacks.on_refresh.clone();
                on_refresh(self.window_days, req_gen);
            }
            Err(err) => {
                self.hill_climb_form_error = Some(translate_error_ko(&err));
            }
        }
        cx.notify();
    }

    fn render_stat_card(
        palette: &ThemePalette,
        id: &'static str,
        label: &'static str,
        value: impl Into<SharedString>,
        detail: impl Into<SharedString>,
    ) -> Stateful<Div> {
        card_surface_flat(palette)
            .id(id)
            .min_w(px(dim::legacy::D140))
            .flex_1()
            .p(px(space::S3U))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::H2))
                    .line_height(px(type_scale::LH_H2))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child(value.into()),
            )
            .child(
                div()
                    .min_w(px(dim::legacy::D80))
                    .text_size(px(type_scale::XS3))
                    .line_height(px(type_scale::LH_XS3))
                    .text_color(rgb(palette.fg4))
                    .child(detail.into()),
            )
    }

    fn render_progress_bar(palette: &ThemePalette, ratio: f64, tone: StatusTone) -> Div {
        let clamped = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (fill_fg, _, _) = palette.badge_colors(tone);
        let fill_width_pct = (clamped * 100.0).round() as u32;
        div()
            .w_full()
            .h(px(space::S1_5U))
            .rounded(px(radius::PILL))
            .bg(rgb(palette.s2))
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(gpui::relative(fill_width_pct as f32 / 100.0))
                    .rounded(px(radius::PILL))
                    .bg(fill_fg),
            )
    }

    fn render_bot_card(palette: &ThemePalette, bot: &BotHealthEntryDto) -> Div {
        let (glyph, label, tone) = bot_health_badge(bot.health_status);
        let success_ratio = bot.success_rate.unwrap_or(0.0);
        let cache_ratio = bot.cache_hit_ratio.unwrap_or(0.0);
        card_surface(palette)
            .p(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D140))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::TITLE))
                                    .line_height(px(type_scale::LH_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(bot.display_name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "고정 스킬 {}개 · 턴 {}회 · 추정 비용 {}",
                                        bot.pinned_skill_count,
                                        bot.usage_turns,
                                        format_usd(bot.estimated_cost_usd)
                                    )),
                            ),
                    )
                    .child(status_pill(palette, glyph, label, tone)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child("완료율"),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(format!(
                                        "{} ({} 완료 · {} 실패 · {} 진행 중)",
                                        format_percent(bot.success_rate),
                                        bot.done_count,
                                        bot.failed_count,
                                        bot.open_count
                                    )),
                            ),
                    )
                    .child(Self::render_progress_bar(palette, success_ratio, tone)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child("캐시 적중률"),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(format_percent(bot.cache_hit_ratio)),
                            ),
                    )
                    .child(Self::render_progress_bar(
                        palette,
                        cache_ratio,
                        StatusTone::Running,
                    )),
            )
    }

    fn render_skill_row(palette: &ThemePalette, skill: &SkillHealthEntryDto) -> Div {
        let (glyph, badge_label, tone) = skill_health_badge(skill);
        card_surface_flat(palette)
            .p(px(space::S3U))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .min_w(px(dim::legacy::D160))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX3))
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
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(skill.skill_id.clone()),
                            )
                            .child(neutral_chip(
                                palette,
                                if skill.bundled_present {
                                    "기본 제공"
                                } else {
                                    "로컬 전용"
                                },
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(format_skill_metrics(skill)),
                    ),
            )
            .child(status_pill(palette, glyph, badge_label, tone))
    }

    fn render_bot_health_tab(&self, palette: &ThemePalette, cx: &mut Context<Self>) -> Div {
        let mut col = div().w_full().flex().flex_col().gap(px(space::S4U)).child(
            well_surface(palette)
                .id("health-studio-bot-health-intro")
                .w_full()
                .p(px(space::S3U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg2))
                .child("최근 기간 동안 각 봇이 얼마나 안정적으로 완료됐는지, 캐시를 얼마나 재사용했는지, 비용이 얼마나 들었는지 한눈에 확인합니다."),
        );

        let mut filter_bar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U));

        let mut window_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for days in HEALTH_WINDOW_OPTIONS {
            let active = self.window_days == days;
            let (bg, fg) = if active {
                primary_action_style(palette, true)
            } else {
                (rgb(palette.s2), rgb(palette.fg2))
            };
            window_row = window_row.child(
                div()
                    .id(SharedString::from(format!("health-window-{days}d")))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::PILL))
                    .bg(bg)
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_color(fg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.window_days = days;
                            let req_gen = this.begin_loading(cx);
                            let on_refresh = this.callbacks.on_refresh.clone();
                            on_refresh(days, req_gen);
                        }),
                    )
                    .child(format!("{days}일")),
            );
        }

        let mut status_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for filter in BotHealthFilter::ALL {
            let active = self.bot_filter == filter;
            let (bg, fg) = if active {
                primary_action_style(palette, true)
            } else {
                (rgb(palette.s2), rgb(palette.fg2))
            };
            status_row = status_row.child(
                div()
                    .id(filter.id())
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::PILL))
                    .bg(bg)
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_color(fg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.bot_filter = filter;
                            cx.notify();
                        }),
                    )
                    .child(filter.label_ko()),
            );
        }

        filter_bar = filter_bar
            .child(self.probe_children("health-window-row", window_row))
            .child(self.probe_children("health-status-row", status_row));
        col = col.child(self.probe_children("health-filter-bar", filter_bar));

        let Some(summary) = &self.snapshot.health_summary else {
            let message = self
                .snapshot
                .health_error
                .as_deref()
                .map(translate_error_ko)
                .unwrap_or_else(|| {
                    if self.loading {
                        "봇·스킬 상태 정보를 불러오는 중입니다…".to_string()
                    } else {
                        "표시할 봇·스킬 상태 데이터가 아직 없습니다.".to_string()
                    }
                });
            return col.child(
                well_surface(palette)
                    .p(px(space::legacy::PX18))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child(message),
            );
        };

        let attention = summary.summary.degraded_bots + summary.summary.failing_bots;
        let total_cost = total_estimated_cost_usd(summary);
        let stats_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(space::S2_5U))
            .child(Self::render_stat_card(
                palette,
                "health-stat-total-bots",
                "전체 봇",
                summary.summary.total_bots.to_string(),
                format!("최근 {}일", summary.window_days),
            ))
            .child(Self::render_stat_card(
                palette,
                "health-stat-healthy-bots",
                "정상",
                summary.summary.healthy_bots.to_string(),
                format!("쉬는 중 {}", summary.summary.idle_bots),
            ))
            .child(Self::render_stat_card(
                palette,
                "health-stat-attention-bots",
                "주의·실패",
                attention.to_string(),
                format!(
                    "주의 {} · 실패 {}",
                    summary.summary.degraded_bots, summary.summary.failing_bots
                ),
            ))
            .child(Self::render_stat_card(
                palette,
                "health-stat-cache-hit",
                "캐시 적중률",
                format_percent(summary.summary.overall_cache_hit_ratio),
                "입력 토큰 기준",
            ))
            .child(Self::render_stat_card(
                palette,
                "health-stat-cost",
                "추정 비용",
                format_usd(total_cost),
                "기록된 사용량 기준",
            ))
            .child(Self::render_stat_card(
                palette,
                "health-stat-skills",
                "고정 스킬",
                summary.summary.total_pinned_skills.to_string(),
                format!("기본 제공 {}종", summary.bundled_skill_count),
            ));
        col = col.child(stats_row);

        let visible_bots = filter_bots(&summary.bots, self.bot_filter);
        let mut bots_section = div().w_full().flex().flex_col().gap(px(space::S2U)).child(
            div()
                .text_size(px(type_scale::TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(format!("봇별 실행 상태 ({})", visible_bots.len())),
        );
        if visible_bots.is_empty() {
            bots_section = bots_section.child(
                well_surface(palette)
                    .p(px(space::S3_5U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("선택한 상태에 해당하는 봇이 없습니다."),
            );
        } else {
            for bot in visible_bots {
                bots_section = bots_section.child(Self::render_bot_card(palette, bot));
            }
        }
        col = col.child(bots_section);

        let mut skills_section = div().w_full().flex().flex_col().gap(px(space::S2U)).child(
            div()
                .text_size(px(type_scale::TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(format!("스킬별 배포·상태 현황 ({})", summary.skills.len())),
        );
        if summary.skills.is_empty() {
            skills_section = skills_section.child(
                well_surface(palette)
                    .p(px(space::S3_5U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("봇에 고정된 스킬이 아직 없습니다."),
            );
        } else {
            for skill in &summary.skills {
                skills_section = skills_section.child(Self::render_skill_row(palette, skill));
            }
        }
        col.child(skills_section)
    }

    fn render_repro_tab(&self, palette: &ThemePalette, cx: &mut Context<Self>) -> Div {
        let mut col = div().w_full().flex().flex_col().gap(px(space::S3_5U));
        let repro_avail = self.is_capability_available(CapabilityId::OncallRepro);
        let server_b_off = self
            .snapshot
            .repro_error
            .as_deref()
            .is_some_and(|e| e.contains("capability_unavailable"));
        let disabled_b_off = !repro_avail || server_b_off || is_oncall_repro_disabled();

        let (needs_fg, needs_bg, needs_border) = palette.badge_colors(StatusTone::Needs);
        col = col.child(
            div()
                .id("health-studio-repro-safety-banner")
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(needs_bg)
                .border_1()
                .border_color(needs_border)
                .flex()
                .items_start()
                .gap(px(space::S2_5U))
                .child(icon_svg(IconName::Shield, 16.0, needs_fg))
                .child(
                    div()
                        .min_w(px(dim::legacy::D180))
                        .flex_1()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg2))
                        .child(
                            "앱이나 서비스에 문제가 생겼을 때, 최근 변경 전후를 비교해 문제를 다시 확인하는 점검 계획을 미리 만들어 둡니다. 계획 생성과 승인 기록만 관리하며 코드나 실행 기록을 자동으로 바꾸지 않습니다. 민감한 정보는 저장 전에 가려지며, 재현 결과가 완료 판정이나 코드 병합 승인을 대신하지 않습니다.",
                        ),
                ),
        );

        if let Some(notice) = &self.action_notice {
            col = col.child(
                well_surface(palette)
                    .p(px(space::S2_5U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(notice.clone()),
            );
        }

        if disabled_b_off {
            return col.child(
                well_surface(palette)
                    .p(px(space::S4U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("확장 기능이 비활성화되어 문제 재현 기능이 꺼져 있습니다."),
            );
        }

        let mut surface_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for surface in [
            ReproSurfaceDto::Gpui,
            ReproSurfaceDto::Web,
            ReproSurfaceDto::Api,
            ReproSurfaceDto::Ios,
            ReproSurfaceDto::Android,
        ] {
            let active = self.repro_surface == surface;
            let (bg, fg) = if active {
                primary_action_style(palette, true)
            } else {
                (rgb(palette.s2), rgb(palette.fg2))
            };
            surface_row = surface_row.child(
                div()
                    .id(SharedString::from(format!(
                        "health-studio-surface-{}",
                        surface_id(surface)
                    )))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::PILL))
                    .bg(bg)
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_color(fg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.repro_surface = surface;
                            cx.notify();
                        }),
                    )
                    .child(surface_label_ko(surface)),
            );
        }

        let create_enabled = !self.submitting_plan;
        let (btn_bg, btn_fg) = primary_action_style(palette, create_enabled);
        let selected_surface = self.repro_surface;
        let create_card = card_surface_flat(palette)
            .p(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .text_size(px(type_scale::TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("최근 변경 비교 점검 계획 만들기"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(
                        "확인할 영역(데스크톱·웹·서버 API·iOS·Android)을 고른 뒤 버튼을 누르면, 직전 버전(HEAD~1)과 현재 버전(main)을 안전하게 비교할 단계와 확인 기록 초안을 만듭니다. 유료 AI 호출 없이 무료로 실행됩니다.",
                    ),
            )
            .child(self.probe_children("health-repro-surfaces", surface_row))
            .child(self.probe_children(
                "health-repro-create-actions",
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(neutral_chip(palette, "HEAD~1 → main"))
                    .child(
                        div()
                            .id("health-studio-create-repro-btn")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::legacy::PX7))
                            .rounded(px(radius::MD))
                            .bg(btn_bg)
                            .text_color(btn_fg)
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if this.submitting_plan {
                                        return;
                                    }
                                    this.submitting_plan = true;
                                    this.action_notice = None;
                                    let surface_ko = surface_label_ko(selected_surface);
                                    let req = CreateOncallReproPlanRequest {
                                        title: format!("{surface_ko} 회귀 점검 재현 계획"),
                                        incident_summary: format!(
                                            "{surface_ko} 영역에서 직전 버전(HEAD~1)과 현재 버전(main)의 동작 차이를 읽기 전용으로 확인합니다."
                                        ),
                                        error_log: None,
                                        surface: Some(selected_surface),
                                        baseline_ref: Some("HEAD~1".to_string()),
                                        target_ref: Some("main".to_string()),
                                        affected_route: None,
                                    };
                                    let on_create = this.callbacks.on_create_repro_plan.clone();
                                    if let Some((client, _)) = this.backend_client_and_runtime() {
                                        this.spawn_repro_task(
                                            cx,
                                            async move {
                                                client
                                                    .create_oncall_repro_plan(&req)
                                                    .await
                                                    .map_err(|e| e.to_string())
                                            },
                                            |view, result, cx| view.apply_plan_created(result, cx),
                                        );
                                    } else if this.client_slot.is_some() {
                                        this.apply_plan_created(
                                            Err("Desk 서버에 연결되지 않았습니다".to_string()),
                                            cx,
                                        );
                                    } else {
                                        on_create(req);
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(if self.submitting_plan {
                                "점검 계획 만드는 중…"
                            } else {
                                "점검 계획 만들기"
                            }),
                    ),
            ));
        col = col.child(create_card);

        let Some(repro) = &self.snapshot.repro_runs else {
            let msg = self
                .snapshot
                .repro_error
                .as_deref()
                .map(translate_error_ko)
                .unwrap_or_else(|| "점검 계획 목록을 불러오는 중입니다…".to_string());
            return col.child(
                well_surface(palette)
                    .p(px(space::S3_5U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child(msg),
            );
        };

        col = col.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S2_5U))
                .child(Self::render_stat_card(
                    palette,
                    "repro-stat-total",
                    "전체 점검 계획",
                    repro.total.to_string(),
                    "저장된 계획",
                ))
                .child(Self::render_stat_card(
                    palette,
                    "repro-stat-awaiting",
                    "확인 대기",
                    repro.awaiting_approval.to_string(),
                    "직접 검토 필요",
                ))
                .child(Self::render_stat_card(
                    palette,
                    "repro-stat-approved",
                    "승인 완료",
                    repro.approved.to_string(),
                    "승인 기록됨",
                ))
                .child(Self::render_stat_card(
                    palette,
                    "repro-stat-rejected",
                    "거절됨",
                    repro.rejected.to_string(),
                    "보류·거절",
                )),
        );

        if repro.runs.is_empty() {
            return col.child(
                well_surface(palette)
                    .p(px(space::S4U))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("아직 만든 점검 계획이 없습니다. 위에서 확인할 영역을 고른 뒤 '점검 계획 만들기'를 눌러 시작해 보세요."),
            );
        }

        let selected_plan = self
            .selected_plan_id
            .as_deref()
            .and_then(|id| repro.runs.iter().find(|r| r.plan_id == id))
            .or_else(|| repro.runs.first());

        let mut list_col = div().w_full().flex().flex_col().gap(px(space::S1_5U));
        for plan in &repro.runs {
            let (glyph, label, tone) = approval_status_badge(plan.approval_status);
            let is_selected = selected_plan.is_some_and(|sel| sel.plan_id == plan.plan_id);
            let plan_id = plan.plan_id.clone();
            list_col = list_col.child(
                div()
                    .id(SharedString::from(format!("repro-item-{}", plan.plan_id)))
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(if is_selected { palette.s2 } else { palette.s1 }))
                    .border_1()
                    .border_color(rgba(if is_selected {
                        palette.border_strong
                    } else {
                        palette.border_subtle
                    }))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.selected_plan_id = Some(plan_id.clone());
                            cx.notify();
                        }),
                    )
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D160))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(plan.title.clone()),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} → {} · {}단계",
                                        plan.baseline_ref,
                                        plan.target_ref,
                                        plan.steps.len()
                                    )),
                            ),
                    )
                    .child(status_pill(palette, glyph, label, tone)),
            );
        }
        col = col.child(list_col);

        if let Some(plan) = selected_plan {
            col = col.child(self.render_repro_detail(palette, plan, cx));
        }

        col
    }

    fn render_repro_detail(
        &self,
        palette: &ThemePalette,
        plan: &OncallReproPlanDto,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (a_glyph, a_label, a_tone) = approval_status_badge(plan.approval_status);
        let (s_glyph, s_label, s_tone) = severity_badge(plan.severity);
        let mut detail = card_surface(palette)
            .id("health-studio-repro-detail")
            .p(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(status_pill(palette, a_glyph, a_label, a_tone))
                    .child(status_pill(palette, s_glyph, s_label, s_tone))
                    .child(neutral_chip(
                        palette,
                        format!("{} → {}", plan.baseline_ref, plan.target_ref),
                    )),
            )
            .child(
                div()
                    .text_size(px(type_scale::TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(plan.title.clone()),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child(plan.incident_summary.clone()),
            );

        if plan.approval_status == ReproApprovalStatusDto::AwaitingOwnerApproval {
            let busy = self.deciding_plan_id.as_deref() == Some(plan.plan_id.as_str());
            let (approve_bg, approve_fg) = primary_action_style(palette, !busy);
            let (reject_fg, reject_bg, reject_border) = danger_pill_colors(palette);
            let approve_id = plan.plan_id.clone();
            let reject_id = plan.plan_id.clone();
            detail = detail.child(
                well_surface(palette)
                    .id("health-studio-repro-approval-box")
                    .p(px(space::S3U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("이 읽기 전용 재현 계획을 승인 기록으로 남길까요? 승인 후에도 자동 실행되지는 않습니다."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("health-studio-repro-approve-btn")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S3U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(approve_bg)
                                    .text_color(approve_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if this.deciding_plan_id.is_some() {
                                                return;
                                            }
                                            this.deciding_plan_id = Some(approve_id.clone());
                                            let on_decide =
                                                this.callbacks.on_decide_repro_plan.clone();
                                            if let Some((client, _)) =
                                                this.backend_client_and_runtime()
                                            {
                                                let plan_id = approve_id.clone();
                                                this.spawn_repro_task(
                                                    cx,
                                                    async move {
                                                        client
                                                            .decide_oncall_repro_run(
                                                                &plan_id, "approve", None,
                                                            )
                                                            .await
                                                            .map_err(|e| e.to_string())
                                                    },
                                                    |view, result, cx| {
                                                        view.apply_plan_decided(result, cx);
                                                    },
                                                );
                                            } else if this.client_slot.is_some() {
                                                this.apply_plan_decided(
                                                    Err("Desk 서버에 연결되지 않았습니다"
                                                        .to_string()),
                                                    cx,
                                                );
                                            } else {
                                                on_decide(
                                                    approve_id.clone(),
                                                    "approve".to_string(),
                                                );
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child("승인 기록"),
                            )
                            .child(
                                div()
                                    .id("health-studio-repro-reject-btn")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S3U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(reject_bg)
                                    .border_1()
                                    .border_color(reject_border)
                                    .text_color(reject_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            if this.deciding_plan_id.is_some() {
                                                return;
                                            }
                                            this.deciding_plan_id = Some(reject_id.clone());
                                            let on_decide =
                                                this.callbacks.on_decide_repro_plan.clone();
                                            if let Some((client, _)) =
                                                this.backend_client_and_runtime()
                                            {
                                                let plan_id = reject_id.clone();
                                                this.spawn_repro_task(
                                                    cx,
                                                    async move {
                                                        client
                                                            .decide_oncall_repro_run(
                                                                &plan_id, "reject", None,
                                                            )
                                                            .await
                                                            .map_err(|e| e.to_string())
                                                    },
                                                    |view, result, cx| {
                                                        view.apply_plan_decided(result, cx);
                                                    },
                                                );
                                            } else if this.client_slot.is_some() {
                                                this.apply_plan_decided(
                                                    Err("Desk 서버에 연결되지 않았습니다"
                                                        .to_string()),
                                                    cx,
                                                );
                                            } else {
                                                on_decide(reject_id.clone(), "reject".to_string());
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .child("거절"),
                            ),
                    ),
            );
        } else {
            let actor = plan
                .decision_actor
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("소유자");
            let mut decision_box = well_surface(palette)
                .id("health-studio-repro-decision-summary")
                .p(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!("결정 완료 · {a_label} ({actor})")),
                );
            if let Some(reason) = plan
                .decision_reason
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                decision_box = decision_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("사유: {reason}")),
                );
            }
            detail = detail.child(decision_box);
        }

        let mut steps_col = div().flex().flex_col().gap(px(space::S1_5U)).child(
            div()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(format!("읽기 전용 재현 단계 ({})", plan.steps.len())),
        );
        for step in &plan.steps {
            steps_col = steps_col.child(
                well_surface(palette)
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX3))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D140))
                                    .flex_1()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("{}. {}", step.step_index, step.title)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("최대 {}초 · 읽기 전용", step.max_duration_sec)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(step.action_summary.clone()),
                    ),
            );
        }
        detail = detail.child(steps_col);

        let diag_toggle = div()
            .id("health-studio-repro-diag-toggle")
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .cursor_pointer()
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg2))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.repro_diagnostics_expanded = !this.repro_diagnostics_expanded;
                    cx.notify();
                }),
            )
            .child(icon_svg(
                if self.repro_diagnostics_expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                14.0,
                rgb(palette.fg3).into(),
            ))
            .child("진단 및 증거 영수증");

        let mut diag_box = well_surface(palette)
            .p(px(space::S2_5U))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(diag_toggle);
        if self.repro_diagnostics_expanded {
            diag_box = diag_box
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(format!("계획 ID: {}", plan.plan_id)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(format!("사양 해시: {}", plan.evidence_receipt.spec_sha256)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(format!(
                            "유료 호출: {} · 마스킹 필드: {}",
                            plan.evidence_receipt.paid_llm_calls,
                            plan.evidence_receipt.redacted_field_count
                        )),
                );
        }
        detail.child(diag_box)
    }

    fn render_hill_climb_card(&self, palette: &ThemePalette, run: &HillClimbRunSummaryDto) -> Div {
        let (glyph, verdict_label, tone) = hill_climb_verdict_badge(&run.verdict);
        let winner_label = match run.blind_ab_winner.as_deref() {
            Some("candidate") => "후보안 우세",
            Some("incumbent") => "기존안 유지",
            _ => "비교 대기",
        };
        let mut card = card_surface(palette)
            .p(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                self.probe_children(
                    "health-hill-card-hdr",
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(format!("{} v{}", run.skill_id, run.skill_version)),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(format!(
                                            "실행 라운드 {} / {} (누적 {} / {}) · 블라인드 A/B: {}",
                                            run.rounds_executed,
                                            run.max_rounds,
                                            run.cumulative_rounds_used,
                                            run.hard_max_rounds_cap,
                                            winner_label
                                        )),
                                ),
                        )
                        .child(
                            self.probe_children(
                                "health-hill-card-pills",
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(neutral_chip(
                                        palette,
                                        format!("향상폭 {}", format_lift_points(run.skill_lift)),
                                    ))
                                    .child(status_pill(palette, glyph, verdict_label, tone)),
                            ),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child("기준 점수 → 최고 점수"),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(format!(
                                        "{} → {}",
                                        format_percent(Some(run.baseline_score)),
                                        format_percent(Some(run.best_score))
                                    )),
                            ),
                    )
                    .child(Self::render_progress_bar(palette, run.best_score, tone)),
            );

        for round in &run.rounds {
            let (r_glyph, r_label, r_tone) = if round.accepted {
                ("●", "채택", StatusTone::Done)
            } else {
                ("○", "기각", StatusTone::Refusal)
            };
            card = card.child(
                well_surface(palette)
                    .p(px(space::legacy::PX9))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D140))
                            .flex_1()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(format!(
                                "라운드 {} · {}",
                                round.round_number, round.candidate_label
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} → {} ({})",
                                        format_percent(Some(round.incumbent_score)),
                                        format_percent(Some(round.candidate_score)),
                                        format_lift_points(round.score_delta)
                                    )),
                            )
                            .child(status_pill(palette, r_glyph, r_label, r_tone)),
                    ),
            );
        }

        card = card.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(neutral_chip(
                    palette,
                    if run.paid_llm_calls == 0 {
                        "유료 호출 0회".to_string()
                    } else {
                        format!("유료 호출 {}회", run.paid_llm_calls)
                    },
                ))
                .when(run.requires_owner_approval_to_swap_pin, |el| {
                    el.child(neutral_chip(palette, "핀 교체: 소유자 승인 필요"))
                }),
        );

        if self.hill_climb_diagnostics_expanded {
            let normalized = run.normalized_verdict();
            let sha_hint = run
                .benchmark_sha256
                .as_deref()
                .map(|s| {
                    let prefix: String = s.chars().take(12).collect();
                    format!(" · 기준 해시: {prefix}")
                })
                .unwrap_or_default();
            card = card.child(
                well_surface(palette)
                    .p(px(space::legacy::PX9))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "실행 ID: {} · 판정: {} ({}) · 유료 호출: {}{sha_hint}",
                        run.run_id, normalized, run.verdict, run.paid_llm_calls
                    )),
            );
        }

        card
    }

    fn render_hill_field(
        palette: &ThemePalette,
        label: &'static str,
        field: &Entity<BrowserField>,
    ) -> Div {
        div()
            .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .child(label),
            )
            .child(div().w_full().flex().child(field.clone()))
    }

    fn render_hill_climb_form(
        &self,
        palette: &ThemePalette,
        cap: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let clamped_cap = cap.clamp(1, HEALTH_STUDIO_MAX_HILL_ROUNDS);
        let selected_rounds = self.hill_max_rounds.clamp(1, clamped_cap);
        let mut rounds_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for round in 1..=clamped_cap {
            let active = selected_rounds == round;
            let (bg, fg) = if active {
                primary_action_style(palette, true)
            } else {
                (rgb(palette.s2), rgb(palette.fg2))
            };
            rounds_row = rounds_row.child(
                div()
                    .id(SharedString::from(format!("health-hill-round-{round}")))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::PILL))
                    .bg(bg)
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_color(fg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.hill_max_rounds = round;
                            cx.notify();
                        }),
                    )
                    .child(format!("{round}라운드")),
            );
        }

        let (btn_bg, btn_fg) = primary_action_style(palette, !self.starting_hill_climb);
        let mut form = card_surface_flat(palette)
            .p(px(space::S3_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .text_size(px(type_scale::TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("오프라인 스킬 개선 실행"),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "유료 AI 호출 없이 오프라인 기본 모드로 최대 {clamped_cap}라운드까지 평가합니다. 개선안이 나와도 소유자가 직접 승인하기 전까지 실제 봇 버전은 바뀌지 않습니다."
                    )),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2_5U))
                    .child(Self::render_hill_field(
                        palette,
                        "스킬 ID (선택)",
                        &self.hill_skill_id,
                    ))
                    .child(Self::render_hill_field(
                        palette,
                        "스킬 파일 경로 (선택)",
                        &self.hill_skill_path,
                    )),
            )
            .child(Self::render_hill_field(
                palette,
                "기준 시험 파일 경로 (스킬 파일 직접 지정 시 필수)",
                &self.hill_benchmark_path,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .child("최대 라운드"),
                    )
                    .child(self.probe_children("health-hill-form-rounds", rounds_row)),
            );

        let adv_toggle = div()
            .id("health-studio-hill-adv-toggle")
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .cursor_pointer()
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg2))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.hill_advanced_expanded = !this.hill_advanced_expanded;
                    cx.notify();
                }),
            )
            .child(icon_svg(
                if self.hill_advanced_expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                14.0,
                rgb(palette.fg3).into(),
            ))
            .child("고급 입력 (후보 파일 · 봉인 파일 · 실행 추적)");

        let mut adv_box = well_surface(palette)
            .p(px(space::S2_5U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(adv_toggle);
        if self.hill_advanced_expanded {
            adv_box = adv_box
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::S2_5U))
                        .child(Self::render_hill_field(
                            palette,
                            "봉인 파일 경로 (선택)",
                            &self.hill_seal_path,
                        ))
                        .child(Self::render_hill_field(
                            palette,
                            "실행 추적 경로 (선택)",
                            &self.hill_traces_path,
                        )),
                )
                .child(Self::render_hill_field(
                    palette,
                    "후보 스킬 파일 경로 (쉼표 구분 · 최대 3개)",
                    &self.hill_candidates,
                ));
        }
        form = form.child(adv_box);

        if let Some(err) = &self.hill_climb_form_error {
            let (err_fg, err_bg, err_border) = danger_pill_colors(palette);
            form = form.child(
                div()
                    .id("health-studio-hill-form-error")
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(err_bg)
                    .border_1()
                    .border_color(err_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(err_fg)
                    .child(err.clone()),
            );
        }

        form.child(
            self.probe_children(
                "health-hill-form-actions",
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(neutral_chip(
                        palette,
                        format!("유료 호출 0회 · 최대 {clamped_cap}회"),
                    ))
                    .child(
                        div()
                            .id("health-studio-hill-start-btn")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(btn_bg)
                            .text_color(btn_fg)
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.submit_hill_climb(cx);
                                }),
                            )
                            .child(if self.starting_hill_climb {
                                "개선 시험 실행 중…"
                            } else {
                                "오프라인 개선 실행"
                            }),
                    ),
            ),
        )
    }

    fn render_hill_climb_tab(&self, palette: &ThemePalette, cx: &mut Context<Self>) -> Div {
        let mut col = div().w_full().flex().flex_col().gap(px(space::S3_5U));
        let cap = self
            .snapshot
            .hill_climb_runs
            .as_ref()
            .map(|h| h.hard_max_rounds_cap)
            .unwrap_or(HEALTH_STUDIO_MAX_HILL_ROUNDS);

        let (run_fg, run_bg, run_border) = palette.badge_colors(StatusTone::Running);
        col = col.child(
            div()
                .id("health-studio-hill-climb-banner")
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(run_bg)
                .border_1()
                .border_color(run_border)
                .flex()
                .items_start()
                .gap(px(space::S2_5U))
                .child(icon_svg(IconName::Shield, 16.0, run_fg))
                .child(
                    div()
                        .min_w(px(dim::legacy::D180))
                        .flex_1()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg2))
                        .child(format!(
                            "봇이 쓰는 스킬(작업 지침)을 유료 AI 호출 없이 오프라인 시험으로 최대 {cap}회까지 단계별로 다듬어 비교하는 기능입니다. 시험 점수가 올라도 사용자가 직접 승인하기 전까지 실제 봇에 적용된 버전은 바뀌지 않습니다."
                        )),
                ),
        );

        col = col.child(self.render_hill_climb_form(palette, cap, cx));

        if let Some(last) = &self.last_started_hill_climb {
            let (l_glyph, l_label, l_tone) = hill_climb_verdict_badge(&last.run.verdict);
            col = col.child(
                well_surface(palette)
                    .id("health-studio-hill-last-started")
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
                            .flex_1()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(format!(
                                "최근 실행 완료: {} · 종료 코드 {}",
                                last.run.skill_id, last.exit_code
                            )),
                    )
                    .child(status_pill(palette, l_glyph, l_label, l_tone)),
            );
        }

        let Some(data) = &self.snapshot.hill_climb_runs else {
            let msg = self
                .snapshot
                .hill_climb_error
                .as_deref()
                .map(translate_error_ko)
                .unwrap_or_else(|| "스킬 자동 개선 시험 기록을 불러오는 중입니다…".to_string());
            let (btn_bg, btn_fg) = primary_action_style(palette, !self.loading);
            return col.child(
                well_surface(palette)
                    .p(px(space::S3_5U))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
                            .flex_1()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg3))
                            .child(msg),
                    )
                    .child(
                        div()
                            .id("health-studio-hill-retry-btn")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(btn_bg)
                            .text_color(btn_fg)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let req_gen = this.begin_loading(cx);
                                    let on_refresh = this.callbacks.on_refresh.clone();
                                    on_refresh(this.window_days, req_gen);
                                }),
                            )
                            .child("다시 불러오기"),
                    ),
            );
        };

        col = col.child(
            self.probe_children(
                "health-hill-stats",
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2_5U))
                    .child(Self::render_stat_card(
                        palette,
                        "hill-climb-stat-total",
                        "전체 시험",
                        data.total_runs.to_string(),
                        "오프라인 기록",
                    ))
                    .child(Self::render_stat_card(
                        palette,
                        "hill-climb-stat-passing",
                        "개선 성공",
                        data.passing_runs.to_string(),
                        "기준 점수 통과",
                    ))
                    .child(Self::render_stat_card(
                        palette,
                        "hill-climb-stat-escalated",
                        "직접 검토 필요",
                        data.escalated_runs.to_string(),
                        "상한·차단·보류",
                    ))
                    .child(Self::render_stat_card(
                        palette,
                        "hill-climb-stat-cap",
                        "최대 반복 횟수",
                        format!("{cap}회"),
                        "자동 중단 기준",
                    )),
            ),
        );

        if data.runs.is_empty() {
            let (btn_bg, btn_fg) = primary_action_style(palette, !self.loading);
            return col.child(
                well_surface(palette)
                    .p(px(space::S4U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("아직 실행한 스킬 개선 시험이 없습니다"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child("고정된 시험 기준으로 오프라인 스킬 개선을 실행하면 단계별 점수 변화와 승인 대기 결과가 이곳에 모입니다."),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("health-studio-hill-empty-refresh-btn")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::MD))
                                    .bg(btn_bg)
                                    .text_color(btn_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let req_gen = this.begin_loading(cx);
                                            let on_refresh = this.callbacks.on_refresh.clone();
                                            on_refresh(this.window_days, req_gen);
                                        }),
                                    )
                                    .child("기록 새로고침"),
                            ),
                    ),
            );
        }

        col = col.child(
            div()
                .id("health-studio-hill-diag-toggle")
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .cursor_pointer()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.hill_climb_diagnostics_expanded =
                            !this.hill_climb_diagnostics_expanded;
                        cx.notify();
                    }),
                )
                .child(icon_svg(
                    if self.hill_climb_diagnostics_expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    14.0,
                    rgb(palette.fg3).into(),
                ))
                .child("진단 정보 표시"),
        );

        for run in &data.runs {
            col = col.child(self.render_hill_climb_card(palette, run));
        }

        col
    }
}

impl Focusable for HealthStudioPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HealthStudioPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_capability_available(CapabilityId::OncallRepro) {
            let req_gen = self.latest_request_gen;
            if self.repro_loaded_for_gen != Some(req_gen)
                && let Some((client, _)) = self.backend_client_and_runtime()
            {
                self.repro_loaded_for_gen = Some(req_gen);
                self.spawn_repro_task(
                    cx,
                    async move {
                        client
                            .get_oncall_repro_runs(50)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    move |view, result, cx| view.apply_repro_runs(req_gen, result, cx),
                );
            }
        }
        let palette = ThemePalette::for_mode(self.theme_mode);
        let awaiting_repro = self
            .snapshot
            .repro_runs
            .as_ref()
            .map(|r| r.awaiting_approval)
            .unwrap_or(0);

        let header = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S5U))
            .py(px(space::S3_5U))
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .min_w(px(dim::legacy::D180))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(icon_svg(IconName::Sparkles, 18.0, rgb(palette.fg2).into()))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::H2))
                                    .line_height(px(type_scale::LH_H2))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("봇·스킬 운영 점검"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg3))
                            .child("봇의 실행 상태와 비용을 확인하고, 문제가 생긴 작업을 안전하게 점검·개선하는 화면입니다."),
                    ),
            )
            .child(
                div()
                    .id("health-studio-refresh-btn")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            let req_gen = this.begin_loading(cx);
                            let on_refresh = this.callbacks.on_refresh.clone();
                            on_refresh(this.window_days, req_gen);
                        }),
                    )
                    .child(icon_svg(IconName::Refresh, 13.0, rgb(palette.fg2).into()))
                    .child(if self.loading {
                        "불러오는 중…"
                    } else {
                        "새로고침"
                    }),
            );

        let mut tabs_bar = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S5U))
            .py(px(space::S2_5U))
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for tab in HealthStudioTab::ALL {
            let active = self.active_tab == tab;
            let (bg, fg) = if active {
                primary_action_style(palette, true)
            } else {
                (rgb(palette.s2), rgb(palette.fg2))
            };
            let label = if tab == HealthStudioTab::OncallRepro && awaiting_repro > 0 {
                format!("{} ({awaiting_repro})", tab.label_ko())
            } else {
                tab.label_ko().to_string()
            };
            tabs_bar = tabs_bar.child(
                div()
                    .id(tab.id())
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::PILL))
                    .bg(bg)
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_color(fg)
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_tab(tab, cx);
                        }),
                    )
                    .child(label),
            );
        }

        let body_inner = div()
            .w_full()
            .px(px(space::S5U))
            .py(px(space::legacy::PX18))
            .pb(px(space::legacy::PX36))
            .child(match self.active_tab {
                HealthStudioTab::BotHealth => self.render_bot_health_tab(palette, cx),
                HealthStudioTab::OncallRepro => self.render_repro_tab(palette, cx),
                HealthStudioTab::HillClimb => self.render_hill_climb_tab(palette, cx),
            });

        div()
            .id("health-studio-pane")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex_1()
            .min_w(px(dim::legacy::D320))
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .child(self.probe_children("health-header", header))
            .child(self.probe_children("health-tabs", tabs_bar))
            .child(render_block_scroll_viewport(
                "health-studio-scroll",
                &self.scroll_handle,
                body_inner,
            ))
    }
}

#[cfg(test)]
mod tests {
    use desk_protocol::{
        BotHealthEntryDto, BotHealthStatusDto, BotSkillHealthSummaryDto, BotSkillHealthTotalsDto,
    };

    use super::*;

    fn sample_summary() -> BotSkillHealthSummaryDto {
        BotSkillHealthSummaryDto {
            schema_version: "bot-skill-health/1".to_string(),
            generated_at: "2026-12-03T06:00:00Z".to_string(),
            window_days: 7,
            bundled_skill_count: 76,
            summary: BotSkillHealthTotalsDto {
                window_days: 7,
                total_bots: 2,
                healthy_bots: 1,
                degraded_bots: 0,
                failing_bots: 1,
                idle_bots: 0,
                total_pinned_skills: 3,
                open_orphaned_messages: 0,
                overall_cache_hit_ratio: Some(0.8),
            },
            bots: vec![
                BotHealthEntryDto {
                    bot_id: "bot-a".to_string(),
                    slug: "bot-a".to_string(),
                    display_name: "알파 봇".to_string(),
                    state: "active".to_string(),
                    pinned_skill_count: 2,
                    total_assistant_messages: 10,
                    done_count: 10,
                    failed_count: 0,
                    open_count: 0,
                    success_rate: Some(1.0),
                    usage_turns: 10,
                    input_tokens: 1000,
                    cache_read_tokens: 4000,
                    cache_write_tokens: 0,
                    cache_hit_ratio: Some(0.8),
                    estimated_cost_usd: 0.25,
                    health_status: BotHealthStatusDto::Healthy,
                },
                BotHealthEntryDto {
                    bot_id: "bot-b".to_string(),
                    slug: "bot-b".to_string(),
                    display_name: "베타 봇".to_string(),
                    state: "active".to_string(),
                    pinned_skill_count: 1,
                    total_assistant_messages: 4,
                    done_count: 1,
                    failed_count: 3,
                    open_count: 0,
                    success_rate: Some(0.25),
                    usage_turns: 4,
                    input_tokens: 500,
                    cache_read_tokens: 500,
                    cache_write_tokens: 0,
                    cache_hit_ratio: Some(0.5),
                    estimated_cost_usd: 0.15,
                    health_status: BotHealthStatusDto::Failing,
                },
            ],
            skills: Vec::new(),
        }
    }

    #[test]
    fn bot_filtering_and_cost_aggregation_work_accurately() {
        let summary = sample_summary();
        assert_eq!(filter_bots(&summary.bots, BotHealthFilter::All).len(), 2);
        assert_eq!(
            filter_bots(&summary.bots, BotHealthFilter::Healthy).len(),
            1
        );
        assert_eq!(
            filter_bots(&summary.bots, BotHealthFilter::Failing).len(),
            1
        );
        assert_eq!(filter_bots(&summary.bots, BotHealthFilter::Idle).len(), 0);
        assert!((total_estimated_cost_usd(&summary) - 0.40).abs() < 1e-6);
    }

    #[test]
    fn unknown_verdict_and_error_translation_hide_raw_protocol_codes() {
        let (_, label, tone) = hill_climb_verdict_badge("UNKNOWN_RAW_ENUM");
        assert_eq!(label, "확인 필요");
        assert_eq!(tone, StatusTone::Idle);

        let msg = translate_error_ko("owner_approval_required: desktop owner required");
        assert!(!msg.contains("owner_approval_required"));
        assert!(msg.contains("데스크톱 소유자"));

        for (raw, expected_substr) in [
            ("invalid_git_ref", "Git 참조"),
            ("plan_not_found", "찾을 수 없습니다"),
            ("secret_redaction_failed", "민감 정보 보호"),
            ("payload_too_large", "입력 크기"),
            ("http error 401: unauthorized", "인증 세션"),
            ("http error 403: forbidden", "권한"),
        ] {
            let translated = translate_error_ko(raw);
            assert!(
                translated.contains(expected_substr),
                "expected '{expected_substr}' in '{translated}' for '{raw}'"
            );
            assert!(!translated.contains(raw));
        }

        assert_eq!(surface_id(ReproSurfaceDto::Web), "web");
        assert_eq!(surface_id(ReproSurfaceDto::Gpui), "gpui");
        assert_eq!(surface_id(ReproSurfaceDto::Api), "api");
        assert_eq!(surface_id(ReproSurfaceDto::Ios), "ios");
        assert_eq!(surface_id(ReproSurfaceDto::Android), "android");
    }

    #[test]
    fn class_b_off_guard_matches_exact_one_only() {
        assert!(desk_protocol::is_class_b_off_value(Some("1")));
        assert!(!desk_protocol::is_class_b_off_value(Some("true")));
        assert!(!desk_protocol::is_class_b_off_value(Some("0")));
        assert!(!desk_protocol::is_class_b_off_value(None));
    }

    #[test]
    fn dark_and_light_palettes_support_all_health_studio_badges() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for status in [
                BotHealthStatusDto::Healthy,
                BotHealthStatusDto::Degraded,
                BotHealthStatusDto::Failing,
                BotHealthStatusDto::Idle,
            ] {
                let (_, label, tone) = bot_health_badge(status);
                assert!(!label.is_empty());
                let _ = palette.badge_colors(tone);
            }
            for skill in [
                SkillHealthEntryDto {
                    skill_id: "tdd".to_string(),
                    pinned_bot_count: 1,
                    bundled_present: true,
                    active_bots: vec!["bot-coord".to_string()],
                    healthy_bots: 1,
                    failing_bots: 0,
                    sample_count: None,
                },
                SkillHealthEntryDto {
                    skill_id: "measured-ok".to_string(),
                    pinned_bot_count: 1,
                    bundled_present: true,
                    active_bots: vec!["bot-coord".to_string()],
                    healthy_bots: 1,
                    failing_bots: 0,
                    sample_count: Some(3),
                },
                SkillHealthEntryDto {
                    skill_id: "local-only".to_string(),
                    pinned_bot_count: 1,
                    bundled_present: false,
                    active_bots: vec!["bot-coord".to_string()],
                    healthy_bots: 0,
                    failing_bots: 0,
                    sample_count: None,
                },
                SkillHealthEntryDto {
                    skill_id: "failing".to_string(),
                    pinned_bot_count: 1,
                    bundled_present: true,
                    active_bots: vec!["bot-fail".to_string()],
                    healthy_bots: 0,
                    failing_bots: 1,
                    sample_count: None,
                },
            ] {
                let (_, label, tone) = skill_health_badge(&skill);
                assert!(!label.is_empty());
                let _ = palette.badge_colors(tone);
            }
            for approval in [
                ReproApprovalStatusDto::AwaitingOwnerApproval,
                ReproApprovalStatusDto::ApprovedForSandbox,
                ReproApprovalStatusDto::Rejected,
            ] {
                let (_, label, tone) = approval_status_badge(approval);
                assert!(!label.is_empty());
                let _ = palette.badge_colors(tone);
            }
        }
    }

    #[test]
    fn unmeasured_skill_health_never_reports_stable_even_when_pinned_bot_is_healthy() {
        let repro_uninstrumented = SkillHealthEntryDto {
            skill_id: "tdd".to_string(),
            pinned_bot_count: 1,
            bundled_present: true,
            active_bots: vec!["bot-coord".to_string()],
            healthy_bots: 1,
            failing_bots: 0,
            sample_count: None,
        };
        let (glyph, label, tone) = skill_health_badge(&repro_uninstrumented);
        assert_eq!(glyph, "○");
        assert_eq!(label, "미계측");
        assert_eq!(tone, StatusTone::Idle);
        assert_ne!(label, "안정");
        assert_ne!(tone, StatusTone::Done);
        let subtitle = format_skill_metrics(&repro_uninstrumented);
        assert!(subtitle.contains("실행 표본 미계측"));
        assert!(!subtitle.contains("안정"));

        let zero_samples = SkillHealthEntryDto {
            sample_count: Some(0),
            ..repro_uninstrumented.clone()
        };
        assert_eq!(
            skill_health_badge(&zero_samples),
            ("○", "미계측", StatusTone::Idle)
        );
        assert!(format_skill_metrics(&zero_samples).contains("실행 표본 미계측"));

        let idle_bot_only = SkillHealthEntryDto {
            skill_id: "idle-skill".to_string(),
            pinned_bot_count: 1,
            bundled_present: true,
            active_bots: Vec::new(),
            healthy_bots: 0,
            failing_bots: 0,
            sample_count: None,
        };
        assert_eq!(
            skill_health_badge(&idle_bot_only),
            ("○", "미계측", StatusTone::Idle)
        );

        let measured_healthy = SkillHealthEntryDto {
            sample_count: Some(5),
            ..repro_uninstrumented.clone()
        };
        assert_eq!(
            skill_health_badge(&measured_healthy),
            ("●", "안정", StatusTone::Done)
        );
        assert!(format_skill_metrics(&measured_healthy).contains("실행 표본 5회"));

        let measured_degraded = SkillHealthEntryDto {
            healthy_bots: 0,
            sample_count: Some(5),
            ..repro_uninstrumented.clone()
        };
        assert_eq!(
            skill_health_badge(&measured_degraded),
            ("▲", "확인 필요", StatusTone::Needs)
        );

        let failing = SkillHealthEntryDto {
            failing_bots: 1,
            ..repro_uninstrumented.clone()
        };
        assert_eq!(
            skill_health_badge(&failing),
            ("✕", "실패 감지", StatusTone::Failed)
        );

        let unbundled = SkillHealthEntryDto {
            bundled_present: false,
            ..repro_uninstrumented
        };
        assert_eq!(
            skill_health_badge(&unbundled),
            ("▲", "확인 필요", StatusTone::Needs)
        );

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let _row = HealthStudioPane::render_skill_row(palette, &zero_samples);
    }

    #[test]
    fn health_studio_source_has_zero_raw_hex_color_literals_per_adr0008() {
        let src = include_str!("health_studio.rs");
        let prod_section = src.split("#[cfg(test)]").next().unwrap_or(src);
        assert!(
            !prod_section.contains("0x"),
            "health_studio.rs must reuse ThemePalette SSOT tokens with zero raw 0x hex colors"
        );
    }

    #[test]
    fn health_studio_copy_uses_plain_korean_labels_per_adr0003() {
        assert_eq!(HealthStudioTab::BotHealth.label_ko(), "봇·스킬 상태");
        assert_eq!(HealthStudioTab::OncallRepro.label_ko(), "문제 재현");
        assert_eq!(HealthStudioTab::HillClimb.label_ko(), "스킬 자동 개선");

        let src = include_str!("health_studio.rs");
        let prod_section = src.split("#[cfg(test)]").next().unwrap_or(src);
        let legacy_studio_title = ["건강", "스튜디오"].join(" ");
        for forbidden in [
            legacy_studio_title.as_str(),
            "힐클라이밍",
            "온콜 자동 재현",
            "봇별 실행 건강",
            "단조 개선",
            "단조 향상",
            "봉인된 벤치마크",
            "릴리스 핀",
            "하드 캡",
            "저장소·원장",
            "대상 표면",
            "증거 영수증 초안",
            "원장 단가 집계",
        ] {
            assert!(
                !prod_section.contains(forbidden),
                "health_studio.rs production copy must not contain literal translation '{forbidden}'"
            );
        }
    }

    #[test]
    fn hill_climb_verdict_badge_normalizes_cli_and_server_verdicts() {
        for (raw, expected_label, expected_tone) in [
            ("pass", "개선 통과", StatusTone::Done),
            ("PASS", "개선 통과", StatusTone::Done),
            ("improved", "점수 개선됨", StatusTone::Done),
            (
                "escalate_step_back",
                "상한 도달 · 재검토",
                StatusTone::Needs,
            ),
            (
                "ESCALATE_STEP_BACK",
                "상한 도달 · 재검토",
                StatusTone::Needs,
            ),
            (
                "blocked_arch_or_ci_gap",
                "구조 개선 필요",
                StatusTone::Failed,
            ),
            ("BLOCKED_ARCH_GAP", "구조 개선 필요", StatusTone::Failed),
            ("benchmark_tampered", "봉인 검증 실패", StatusTone::Failed),
            ("BENCHMARK_TAMPERED", "봉인 검증 실패", StatusTone::Failed),
            ("budget_exceeded", "예산 상한 도달", StatusTone::Refusal),
            ("BUDGET_EXCEEDED", "예산 상한 도달", StatusTone::Refusal),
            ("UNKNOWN_RAW_ENUM", "확인 필요", StatusTone::Idle),
        ] {
            let (_, label, tone) = hill_climb_verdict_badge(raw);
            assert_eq!(label, expected_label, "verdict '{raw}'");
            assert_eq!(tone, expected_tone, "tone '{raw}'");
        }

        for (code, expected_substr) in [
            ("skill_eval_runner_unavailable", "실행 파일"),
            ("missing_hill_climb_inputs", "스킬 파일"),
            ("offline_layer_zero_required", "오프라인"),
            ("invalid_max_rounds", "1회에서 3회"),
            ("hill_climb_read_failed", "시험 기록"),
            ("hill_climb_exec_failed", "시험 실행"),
            ("path_escape", "작업 폴더"),
            ("invalid_plan_id", "계획 ID"),
            ("invalid_window_days", "집계 기간"),
            ("invalid_limit", "조회 개수"),
            ("invalid_request", "요청 입력값"),
            ("method_not_allowed", "요청 방식"),
            ("invalid_candidates", "후보 스킬 경로"),
            ("invalid_skill_id", "스킬 ID"),
            ("invalid_skill_path", "스킬 파일 경로"),
            ("invalid_seal_path", "봉인 파일 경로"),
            ("invalid_traces_path", "실행 추적 파일 경로"),
            ("symlink_rejected", "심볼릭 링크"),
            ("task_join_failed", "내부 작업"),
        ] {
            let msg = translate_error_ko(code);
            assert!(
                msg.contains(expected_substr),
                "expected '{expected_substr}' in '{msg}' for '{code}'"
            );
            assert!(!msg.contains(code));
        }
    }

    #[test]
    fn build_hill_climb_request_validates_inputs_and_clamps_rounds() {
        assert!(
            build_hill_climb_request(
                HillClimbInputs {
                    skill_id: "   ",
                    skill_path: "",
                    benchmark_path: "",
                    seal_path: "",
                    traces_path: "",
                    candidates: "",
                },
                3,
                3
            )
            .is_err()
        );
        assert!(
            build_hill_climb_request(
                HillClimbInputs {
                    skill_id: "",
                    skill_path: "skill-eval-loop/inputs/base/SKILL.md",
                    benchmark_path: "   ",
                    seal_path: "",
                    traces_path: "",
                    candidates: "",
                },
                2,
                3
            )
            .is_err()
        );
        assert!(
            build_hill_climb_request(
                HillClimbInputs {
                    skill_id: "ops-audit",
                    skill_path: "",
                    benchmark_path: "",
                    seal_path: "",
                    traces_path: "",
                    candidates: "a.md, b.md, c.md, d.md",
                },
                3,
                3
            )
            .is_err()
        );

        let id_only = build_hill_climb_request(
            HillClimbInputs {
                skill_id: " ops-audit ",
                skill_path: "",
                benchmark_path: "",
                seal_path: "",
                traces_path: "",
                candidates: "",
            },
            9,
            3,
        )
        .expect("skill_id only should succeed");
        assert_eq!(id_only.skill_id.as_deref(), Some("ops-audit"));
        assert_eq!(id_only.skill_path, None);
        assert_eq!(id_only.benchmark_path, None);
        assert_eq!(id_only.max_rounds, Some(3));
        assert!(id_only.candidate_paths.is_empty());

        let full = build_hill_climb_request(
            HillClimbInputs {
                skill_id: "",
                skill_path: " base/SKILL.md ",
                benchmark_path: " bench.json ",
                seal_path: " bench.seal.json ",
                traces_path: " traces.json ",
                candidates: "c1/SKILL.md, c2/SKILL.md\n",
            },
            0,
            2,
        )
        .expect("explicit paths should succeed");
        assert_eq!(full.skill_id, None);
        assert_eq!(full.skill_path.as_deref(), Some("base/SKILL.md"));
        assert_eq!(full.benchmark_path.as_deref(), Some("bench.json"));
        assert_eq!(full.seal_path.as_deref(), Some("bench.seal.json"));
        assert_eq!(full.traces_path.as_deref(), Some("traces.json"));
        assert_eq!(
            full.candidate_paths,
            vec!["c1/SKILL.md".to_string(), "c2/SKILL.md".to_string()]
        );
        assert_eq!(full.max_rounds, Some(1));
    }
}
